//! Types of `packages/contracts/src/orchestratorMcp.ts`.

use crate::check::{self, Rule};
use crate::custom;
use crate::de;
use crate::json;
use crate::lit;
#[allow(unused_imports)]
use crate::*;
use indexmap::IndexMap;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

string_enum! {
pub enum OrchestratorMcpCreatedThreadStatus {
Idle = "idle",
Preparing = "preparing",
Queued = "queued",
Starting = "starting",
Running = "running",
Waiting = "waiting",
Completed = "completed",
Failed = "failed",
Cancelled = "cancelled",
Interrupted = "interrupted",
RolledBack = "rolled_back",
}
}

string_enum! {
pub enum OrchestratorMcpDelegatedTaskStatus {
Queued = "queued",
Starting = "starting",
Running = "running",
Waiting = "waiting",
Completed = "completed",
Failed = "failed",
Cancelled = "cancelled",
Interrupted = "interrupted",
}
}

string_enum! {
pub enum OrchestratorMcpInteractionMode {
Inherit = "inherit",
Default = "default",
Plan = "plan",
}
}

string_enum! {
pub enum OrchestratorMcpRuntimeMode {
Inherit = "inherit",
ApprovalRequired = "approval-required",
AutoAcceptEdits = "auto-accept-edits",
Auto = "auto",
FullAccess = "full-access",
}
}

string_enum! {
pub enum OrchestratorMcpTaskRole {
Implementation = "implementation",
Research = "research",
Review = "review",
Design = "design",
Test = "test",
General = "general",
}
}

string_enum! {
pub enum OrchestratorMcpTerminalDelegatedTaskStatus {
Completed = "completed",
Failed = "failed",
Cancelled = "cancelled",
Interrupted = "interrupted",
}
}

string_enum! {
pub enum OrchestratorMcpThreadStatus {
Idle = "idle",
Preparing = "preparing",
Queued = "queued",
Starting = "starting",
Running = "running",
Waiting = "waiting",
Completed = "completed",
Interrupted = "interrupted",
Failed = "failed",
Cancelled = "cancelled",
RolledBack = "rolled_back",
}
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpCapabilitiesInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment_id: Option<EnvironmentId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub search: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpCapabilitiesResult {
    #[serde(deserialize_with = "de::required")]
    pub parent_thread_id: Option<ThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub inherited_provider_instance_id: Option<ProviderInstanceId>,
    #[serde(deserialize_with = "de::required")]
    pub inherited_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inherited_options: Option<Vec<ProviderOptionSelection>>,
    pub runtime_mode: RuntimeMode,
    pub interaction_mode: ProviderInteractionMode,
    pub providers: Vec<OrchestratorMcpProviderCapability>,
    pub features: OrchestratorMcpCapabilitiesResultFeatures,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpProviderCapability {
    pub provider_instance_id: ProviderInstanceId,
    pub driver_kind: ProviderDriverKind,
    #[serde(deserialize_with = "de::required")]
    pub display_name: Option<String>,
    pub models: Vec<OrchestratorMcpProviderCapabilityModelsItem>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub omitted_models: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_modes: Option<Vec<RuntimeMode>>,
    pub can_run_child_task: bool,
    pub can_run_cross_provider_child_task: bool,
    pub constraints: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpProviderCapabilityModelsItem {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<Vec<OrchestratorMcpModelOption>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub favorite: Option<lit::True>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpModelOption {
    pub id: String,
    pub values: Vec<ProviderOptionSelectionValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<ProviderOptionSelectionValue>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpCapabilitiesResultFeatures {
    pub app_owned_subagents: bool,
    pub async_polling: bool,
    pub cancellation: bool,
    pub batch_thread_creation: bool,
    pub thread_management: bool,
    pub incremental_thread_read: bool,
    pub scheduled_tasks: bool,
    #[serde(serialize_with = "json::numbers")]
    pub max_batch_threads: f64,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpCreateThreadRequest {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub prompt: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_3"
    )]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<OrchestratorMcpTarget>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_mode: Option<OrchestratorMcpRuntimeMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interaction_mode: Option<OrchestratorMcpInteractionMode>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpTarget {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver_kind: Option<ProviderDriverKind>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_4"
    )]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<OrchestratorMcpTargetOptions>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment_id: Option<EnvironmentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<ProjectId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpCreateThreadsInput {
    #[serde(deserialize_with = "de_vec_orchestrator_mcp_create_thread_reque")]
    pub threads: Vec<OrchestratorMcpCreateThreadRequest>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub client_request_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpCreateThreadsResult {
    pub threads: Vec<OrchestratorMcpCreatedThread>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpCreatedThread {
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    pub status: OrchestratorMcpCreatedThreadStatus,
    pub title: String,
    pub created_by: OrchestrationV2Actor,
    pub creation_source: OrchestrationV2CreationSource,
    pub provider_instance_id: ProviderInstanceId,
    pub model: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpDelegateTaskInput {
    #[serde(deserialize_with = "de_string")]
    pub task: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<JsonText<OrchestratorMcpTarget>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_3"
    )]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<OrchestratorMcpTaskRole>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub isolation: Option<OrchestratorMcpDelegateTaskInputIsolation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<OrchestratorMcpDelegateTaskInputMode>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "json::numbers"
    )]
    pub timeout_ms: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub client_request_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_mode: Option<OrchestratorMcpRuntimeMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interaction_mode: Option<OrchestratorMcpInteractionMode>,
}

string_enum! {
pub enum OrchestratorMcpDelegateTaskInputIsolation {
Shared = "shared",
Worktree = "worktree",
}
}

string_enum! {
pub enum OrchestratorMcpDelegateTaskInputMode {
Async = "async",
Wait = "wait",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpDelegateTaskResult {
    pub task_id: NodeId,
    #[serde(deserialize_with = "de::required")]
    pub child_thread_id: Option<ThreadId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_child: Option<OrchestratorMcpDelegateTaskResultRemoteChild>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub child_run_id: Option<RunId>,
    pub child_node_id: NodeId,
    pub status: OrchestratorMcpDelegatedTaskStatus,
    pub work_state: OrchestratorMcpDelegateTaskResultWorkState,
    pub has_pending_child_runs: bool,
    #[serde(deserialize_with = "de::required")]
    pub latest_terminal_run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub latest_terminal_status: Option<OrchestratorMcpTerminalDelegatedTaskStatus>,
    #[serde(deserialize_with = "de::required")]
    pub latest_terminal_summary: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub latest_terminal_result_context_transfer_id: Option<ContextTransferId>,
    pub provider_instance_id: ProviderInstanceId,
    #[serde(deserialize_with = "de::required")]
    pub model: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub executed_model: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<Vec<ProviderOptionSelection>>,
    #[serde(deserialize_with = "de::required")]
    pub summary: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub result_context_transfer_id: Option<ContextTransferId>,
    pub has_pending_question: bool,
    #[serde(deserialize_with = "de::required")]
    pub pending_approval: Option<OrchestratorMcpDelegateTaskResultPendingApproval>,
    pub wait_timed_out: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpDelegateTaskResultRemoteChild {
    pub environment_id: EnvironmentId,
    pub thread_id: ThreadId,
    pub label: String,
}

string_enum! {
pub enum OrchestratorMcpDelegateTaskResultWorkState {
Working = "working",
WaitingForChildren = "waiting_for_children",
ResultAvailable = "result_available",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpDelegateTaskResultPendingApproval {
    pub request_id: RuntimeRequestId,
    pub kind: ProviderRequestKind,
    pub run_id: RunId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpDeleteScheduledTaskInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment_id: Option<EnvironmentId>,
    pub scheduled_task_id: ScheduledTaskId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpDeleteScheduledTaskResult {
    pub scheduled_task_id: ScheduledTaskId,
    pub deleted: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpEnvironmentLink {
    pub environment_id: EnvironmentId,
    pub label: String,
    pub status: PeerLinkStatus,
    pub access: AuthMcpClientAccess,
    pub expires_at: String,
    #[serde(deserialize_with = "de::required")]
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpEnvironmentLinkInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment_id: Option<EnvironmentId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_4"
    )]
    pub url: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_4"
    )]
    pub hint: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_4"
    )]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_access: Option<AuthMcpClientAccess>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub client_request_id: Option<String>,
}

tagged_union! {
pub enum OrchestratorMcpEnvironmentLinkResult: "status" {
Pending(OrchestratorMcpEnvironmentLinkResultPending) = Some("pending"),
Linked(OrchestratorMcpEnvironmentLinkResultLinked) = Some("linked"),
Declined(OrchestratorMcpEnvironmentLinkResultDeclined) = Some("declined") | Some("cancelled"),
Failed(OrchestratorMcpEnvironmentLinkResultFailed) = Some("failed"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpEnvironmentLinkResultPending {
    pub status: lit::Pending,
    pub turn_item_id: TurnItemId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpEnvironmentLinkResultLinked {
    pub status: lit::Linked,
    pub environment_id: EnvironmentId,
    pub label: String,
    pub access: AuthMcpClientAccess,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpEnvironmentLinkResultDeclined {
    pub status: OrchestratorMcpEnvironmentLinkResultDeclinedStatus,
}

string_enum! {
pub enum OrchestratorMcpEnvironmentLinkResultDeclinedStatus {
Declined = "declined",
Cancelled = "cancelled",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpEnvironmentLinkResultFailed {
    pub status: lit::Failed2,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpEnvironmentLinksResult {
    pub environment_id: EnvironmentId,
    pub links: Vec<OrchestratorMcpEnvironmentLink>,
    pub not_listed: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpEnvironmentUnlinkInput {
    pub environment_id: EnvironmentId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpEnvironmentUnlinkResult {
    pub environment_id: EnvironmentId,
    pub removed: bool,
    pub ended_there: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpFailure {
    #[serde(rename = "_tag")]
    pub tag: lit::OrchestratorMcpFailure,
    pub code: OrchestratorMcpFailureCode,
    pub message: String,
}

string_enum! {
pub enum OrchestratorMcpFailureCode {
CapabilityDenied = "capability_denied",
ParentNotActive = "parent_not_active",
ProviderUnavailable = "provider_unavailable",
ModelUnavailable = "model_unavailable",
RuntimeModeEscalationDenied = "runtime_mode_escalation_denied",
InteractionModeEscalationDenied = "interaction_mode_escalation_denied",
TaskNotFound = "task_not_found",
TaskNotCancellable = "task_not_cancellable",
ThreadNotFound = "thread_not_found",
RunNotFound = "run_not_found",
ThreadNotSendable = "thread_not_sendable",
ThreadNotInterruptible = "thread_not_interruptible",
InvalidRequest = "invalid_request",
OrchestrationError = "orchestration_error",
ThreadCredentialRequired = "thread_credential_required",
TargetRequired = "target_required",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpImportedMessage {
    pub role: OrchestrationThreadSearchSource,
    #[serde(deserialize_with = "de_string_2")]
    pub text: String,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpListScheduledTasksInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment_id: Option<EnvironmentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<ProjectId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduled_task_id: Option<ScheduledTaskId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpListScheduledTasksResult {
    pub tasks: Vec<OrchestratorMcpScheduleTaskResult>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpScheduleTaskResult {
    pub scheduled_task_id: ScheduledTaskId,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    pub enabled: bool,
    pub project_id: ProjectId,
    #[serde(deserialize_with = "de::required")]
    pub bound_thread_id: Option<ThreadId>,
    pub fresh_session: bool,
    #[serde(
        default = "default_orchestrator_mcp_schedule_task_result_send_mode",
        deserialize_with = "de_null_default_scheduled_task_send_mode"
    )]
    pub send_mode: ScheduledTaskSendMode,
    pub schedule: ScheduledTaskSchedule,
    #[serde(deserialize_with = "de::required")]
    pub next_run_at: Option<String>,
    pub last_run_status: ScheduledTaskRunStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_run_queued: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webhook_signature: Option<OrchestratorMcpScheduleTaskResultWebhookSignature>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_by_policy: Option<String>,
}

string_enum! {
pub enum OrchestratorMcpScheduleTaskResultWebhookSignature {
None = "none",
Set = "set",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpRequestSecretInput {
    #[serde(deserialize_with = "de_string_3")]
    pub label: String,
    #[serde(deserialize_with = "de_string_3")]
    pub reason: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_6"
    )]
    pub url: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_4"
    )]
    pub placeholder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery: Option<OrchestratorMcpRequestSecretInputDelivery>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_orchestrator_mcp_request_secr"
    )]
    pub fields: Option<Vec<OrchestratorMcpRequestSecretInputFieldsItem>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_7"
    )]
    pub value: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub timeout_ms: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub client_request_id: Option<String>,
}

string_enum! {
pub enum OrchestratorMcpRequestSecretInputDelivery {
SecretRef = "secretRef",
File = "file",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpRequestSecretInputFieldsItem {
    #[serde(deserialize_with = "de_string_4")]
    pub name: String,
    #[serde(deserialize_with = "de_string_3")]
    pub label: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_4"
    )]
    pub placeholder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub optional: Option<bool>,
}

tagged_union! {
pub enum OrchestratorMcpRequestSecretResult: "status" {
Saved(OrchestratorMcpRequestSecretResultSaved) = Some("saved"),
Saved2(OrchestratorMcpRequestSecretResultSaved2) = Some("saved"),
Saved3(OrchestratorMcpRequestSecretResultSaved3) = Some("saved"),
Declined(OrchestratorMcpRequestSecretResultDeclined) = Some("declined") | Some("cancelled") | Some("timed_out"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpRequestSecretResultSaved {
    pub status: lit::Saved,
    pub secret_ref: SecretRef,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpRequestSecretResultSaved2 {
    pub status: lit::Saved,
    pub file: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpRequestSecretResultSaved3 {
    pub status: lit::Saved,
    pub files: IndexMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpRequestSecretResultDeclined {
    pub status: OrchestratorMcpRequestSecretResultDeclinedStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

string_enum! {
pub enum OrchestratorMcpRequestSecretResultDeclinedStatus {
Declined = "declined",
Cancelled = "cancelled",
TimedOut = "timed_out",
}
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpSaveScheduledTaskInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment_id: Option<EnvironmentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<ProjectId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule: Option<JsonText<ScheduledTaskUpsertSchedule>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_3"
    )]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bind_to_current_thread: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fresh_session: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub send_mode: Option<ScheduledTaskSendMode>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub client_request_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduled_task_id: Option<ScheduledTaskId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpScheduleTaskInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment_id: Option<EnvironmentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<ProjectId>,
    #[serde(deserialize_with = "de_string")]
    pub prompt: String,
    pub schedule: JsonText<ScheduledTaskUpsertSchedule>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_3"
    )]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bind_to_current_thread: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fresh_session: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub send_mode: Option<ScheduledTaskSendMode>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub client_request_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpTaskCancelInput {
    pub task_id: NodeId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_8"
    )]
    pub reason: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub client_request_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpTaskCancelResult {
    pub task_id: NodeId,
    pub status: OrchestratorMcpTaskCancelResultStatus,
}

string_enum! {
pub enum OrchestratorMcpTaskCancelResultStatus {
CancelRequested = "cancel_requested",
Completed = "completed",
Failed = "failed",
Cancelled = "cancelled",
Interrupted = "interrupted",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpTaskStatusInput {
    pub task_id: NodeId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpThreadBackgroundTask {
    #[serde(deserialize_with = "de_string_3")]
    pub task_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    pub kind: OrchestratorMcpThreadBackgroundTaskKind,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_4"
    )]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub awaited: Option<lit::True>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub child_thread_id: Option<ThreadId>,
}

string_enum! {
pub enum OrchestratorMcpThreadBackgroundTaskKind {
Subagent = "subagent",
Command = "command",
Monitor = "monitor",
BackgroundTask = "background_task",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpThreadDetail {
    pub thread_id: ThreadId,
    pub project_id: ProjectId,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    pub created_by: OrchestrationV2Actor,
    pub creation_source: OrchestrationV2CreationSource,
    pub status: OrchestratorMcpThreadStatus,
    #[serde(deserialize_with = "de::required")]
    pub latest_run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub active_run_id: Option<RunId>,
    pub provider_instance_id: ProviderInstanceId,
    pub model: String,
    pub runtime_mode: RuntimeMode,
    pub interaction_mode: ProviderInteractionMode,
    #[serde(deserialize_with = "de::required")]
    pub linked_pull_request: Option<ThreadLinkedPullRequest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull_requests: Option<Vec<OrchestratorMcpThreadPullRequest>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub pull_request_count: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub open_pull_request_count: Option<u64>,
    #[serde(deserialize_with = "de::required")]
    pub title_regeneration: Option<ThreadTitleRegeneration>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub last_title_regeneration: Option<Option<LastThreadTitleRegeneration>>,
    #[serde(deserialize_with = "de::required")]
    pub branch: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub worktree_path: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub parent_thread_id: Option<ThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub relationship_to_parent: Option<OrchestrationV2AppThreadLineageRelationshipToParent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_only: Option<lit::True>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moved_to: Option<OrchestratorMcpThreadDetailMovedTo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegated_from: Option<OrchestrationV2DelegatedFrom>,
    #[serde(deserialize_with = "de_u64")]
    pub run_count: u64,
    #[serde(deserialize_with = "de_u64")]
    pub item_count: u64,
    #[serde(deserialize_with = "de_u64")]
    pub pending_request_count: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_question_request_ids: Option<Vec<RuntimeRequestId>>,
    pub archived: bool,
    pub settled: bool,
    #[serde(deserialize_with = "de::required")]
    pub settled_at: Option<String>,
    pub snoozed: bool,
    #[serde(deserialize_with = "de::required")]
    pub snoozed_until: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<ThreadGroup>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_on_thread_wait: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_background_tasks: Option<Vec<OrchestratorMcpThreadBackgroundTask>>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpThreadPullRequest {
    #[serde(deserialize_with = "de_string_3")]
    pub host: String,
    #[serde(deserialize_with = "de_string_3")]
    pub repository: String,
    #[serde(deserialize_with = "de_u64_2")]
    pub number: u64,
    #[serde(deserialize_with = "de_string_3")]
    pub url: String,
    pub source: ThreadPullRequestLinkSource,
    #[serde(deserialize_with = "de::required")]
    pub state: Option<PullRequestState>,
    pub watching: bool,
    #[serde(deserialize_with = "de::required")]
    pub watch_started_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpThreadDetailMovedTo {
    pub environment_id: EnvironmentId,
    pub label: String,
    pub thread_id: ThreadId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpThreadForceStopInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment_id: Option<EnvironmentId>,
    pub thread_id: ThreadId,
    pub run_id: RunId,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpThreadHandoffInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment_id: Option<EnvironmentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<ProjectId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub continuation_prompt: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpThreadHandoffResult {
    pub state: lit::Proposed,
    #[serde(deserialize_with = "de::required")]
    pub environment_id: Option<EnvironmentId>,
    #[serde(deserialize_with = "de::required")]
    pub label: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpThreadImportInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<ThreadGroup>,
    pub source: OrchestratorMcpThreadImportInputSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<ProjectId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub scratch: Option<String>,
    #[serde(deserialize_with = "de_string_5")]
    pub title: String,
    pub model_selection: ModelSelection,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_mode: Option<RuntimeMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interaction_mode: Option<ProviderInteractionMode>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_4"
    )]
    pub worktree_path: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_9"
    )]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle: Option<OrchestratorMcpThreadImportInputBundle>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_orchestrator_mcp_thread_impor"
    )]
    pub subagent_branches: Option<Vec<OrchestratorMcpThreadImportInputSubagentBranchesItem>>,
    #[serde(deserialize_with = "de_vec_orchestrator_mcp_imported_message")]
    pub messages: Vec<OrchestratorMcpImportedMessage>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub continuation_prompt: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpThreadImportInputSource {
    pub environment_id: EnvironmentId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de_string_6")]
    pub handoff_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpThreadImportInputBundle {
    #[serde(deserialize_with = "de_string_7")]
    pub attachment_id: String,
    #[serde(deserialize_with = "de_option_string_9_2")]
    pub branch: Option<String>,
    #[serde(deserialize_with = "de_string_8")]
    pub tip: String,
    #[serde(deserialize_with = "de_string_8")]
    pub snapshot: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpThreadImportInputSubagentBranchesItem {
    #[serde(deserialize_with = "de_string_9")]
    pub branch: String,
    #[serde(deserialize_with = "de_string_8")]
    pub commit: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpThreadImportResult {
    pub thread_id: ThreadId,
    pub project_id: ProjectId,
    pub created: bool,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpThreadInterruptInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment_id: Option<EnvironmentId>,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_8"
    )]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub client_request_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpThreadInterruptResult {
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    pub status: OrchestratorMcpThreadInterruptResultStatus,
}

string_enum! {
pub enum OrchestratorMcpThreadInterruptResultStatus {
InterruptRequested = "interrupt_requested",
NoActiveRun = "no_active_run",
Completed = "completed",
Failed = "failed",
Cancelled = "cancelled",
Interrupted = "interrupted",
RolledBack = "rolled_back",
}
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpThreadListInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment_id: Option<EnvironmentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<ProjectId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub all_projects: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub client_request_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_orchestrator_mcp_thread_statu"
    )]
    pub statuses: Option<Vec<OrchestratorMcpThreadStatus>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub title_contains: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snoozed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub include_subagents: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub cursor: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_3"
    )]
    pub limit: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpThreadListItem {
    pub thread_id: ThreadId,
    pub project_id: ProjectId,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    pub created_by: OrchestrationV2Actor,
    pub creation_source: OrchestrationV2CreationSource,
    pub status: OrchestratorMcpThreadStatus,
    #[serde(deserialize_with = "de::required")]
    pub latest_run_id: Option<RunId>,
    pub provider_instance_id: ProviderInstanceId,
    pub model: String,
    pub runtime_mode: RuntimeMode,
    pub interaction_mode: ProviderInteractionMode,
    #[serde(deserialize_with = "de::required")]
    pub linked_pull_request: Option<ThreadLinkedPullRequest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull_requests: Option<Vec<OrchestratorMcpThreadPullRequest>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub pull_request_count: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub open_pull_request_count: Option<u64>,
    pub settled: bool,
    #[serde(deserialize_with = "de::required")]
    pub settled_at: Option<String>,
    pub snoozed: bool,
    #[serde(deserialize_with = "de::required")]
    pub snoozed_until: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<ThreadGroup>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_on_thread_wait: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_background_tasks: Option<Vec<OrchestratorMcpThreadBackgroundTask>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_for_input: Option<bool>,
    #[serde(deserialize_with = "de::required")]
    pub parent_thread_id: Option<ThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub relationship_to_parent: Option<OrchestrationV2AppThreadLineageRelationshipToParent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_only: Option<lit::True>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moved_to: Option<OrchestratorMcpThreadDetailMovedTo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegated_from: Option<OrchestrationV2DelegatedFrom>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived_at: Option<String>,
    #[serde(deserialize_with = "de_u64")]
    pub item_count: u64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpThreadListResult {
    #[serde(deserialize_with = "de::required")]
    pub project_id: Option<ProjectId>,
    #[serde(deserialize_with = "de::required")]
    pub current_thread_id: Option<ThreadId>,
    pub threads: Vec<OrchestratorMcpThreadListItem>,
    #[serde(deserialize_with = "de_option_u64_4")]
    pub next_cursor: Option<u64>,
    #[serde(deserialize_with = "de_u64")]
    pub total: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpThreadReadInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment_id: Option<EnvironmentId>,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_id: Option<TurnItemId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub text_offset: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<OrchestratorMcpThreadReadInputView>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_i64"
    )]
    pub after_position: Option<i64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub before_position: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_3"
    )]
    pub limit: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_4_2"
    )]
    pub run_limit: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_5"
    )]
    pub max_chars_per_item: Option<u64>,
}

string_enum! {
pub enum OrchestratorMcpThreadReadInputView {
Messages = "messages",
Activity = "activity",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpThreadReadResult {
    pub thread: OrchestratorMcpThreadDetail,
    pub recent_runs: Vec<OrchestratorMcpThreadRun>,
    pub items: Vec<OrchestratorMcpThreadTimelineItem>,
    #[serde(deserialize_with = "de_option_u64_4")]
    pub next_position: Option<u64>,
    pub has_more: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_u64"
    )]
    pub earlier_position: Option<Option<u64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpThreadRun {
    pub run_id: RunId,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2RunStatus,
    pub provider_instance_id: ProviderInstanceId,
    pub model: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub executed_model: Option<Option<String>>,
    pub requested_at: String,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpThreadTimelineItem {
    #[serde(deserialize_with = "de_u64")]
    pub position: u64,
    pub visibility: OrchestrationV2ProjectedTurnItemVisibility,
    pub source_thread_id: ThreadId,
    pub item_id: TurnItemId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub message_id: Option<MessageId>,
    #[serde(deserialize_with = "de::required")]
    pub created_by: Option<OrchestrationV2Actor>,
    #[serde(deserialize_with = "de::required")]
    pub creation_source: Option<OrchestrationV2CreationSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender_thread_id: Option<ThreadId>,
    pub r#type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_operation: Option<OrchestrationV2FileOperation>,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command_description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command_description_truncated: Option<lit::True>,
    #[serde(deserialize_with = "de::required")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command_input: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command_output: Option<String>,
    pub text_truncated: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_u64"
    )]
    pub next_text_offset: Option<Option<u64>>,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpThreadSendInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment_id: Option<EnvironmentId>,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de_string")]
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<OrchestratorMcpThreadSendInputMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fresh_context: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_schema: Option<IndexMap<String, Value>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub client_request_id: Option<String>,
}

string_enum! {
pub enum OrchestratorMcpThreadSendInputMode {
Auto = "auto",
Queue = "queue",
Steer = "steer",
Restart = "restart",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpThreadSendResult {
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    pub message_id: MessageId,
    pub run_id: RunId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<NodeId>,
    pub status: OrchestrationV2RunStatus,
    pub delivery: OrchestratorMcpThreadSendResultDelivery,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read: Option<bool>,
}

string_enum! {
pub enum OrchestratorMcpThreadSendResultDelivery {
Started = "started",
Queued = "queued",
Steered = "steered",
Restarted = "restarted",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpThreadWaitInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment_id: Option<EnvironmentId>,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "json::numbers"
    )]
    pub timeout_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until_delegated_work_settled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until_output: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpThreadWaitResult {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_question_request_ids: Option<Vec<RuntimeRequestId>>,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    pub status: OrchestratorMcpThreadStatus,
    pub timed_out: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_run: Option<OrchestratorMcpThreadWaitResultResultRun>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub output: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpThreadWaitResultResultRun {
    pub run_id: RunId,
    pub status: OrchestrationV2RunStatus,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorMcpUpdateScheduledTaskInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment_id: Option<EnvironmentId>,
    pub scheduled_task_id: ScheduledTaskId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub prompt: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_3"
    )]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule: Option<JsonText<ScheduledTaskUpsertSchedule>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bind_to_current_thread: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fresh_session: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub send_mode: Option<ScheduledTaskSendMode>,
}

pub type OrchestratorMcpScheduledTask = OrchestratorMcpScheduleTaskResult;

pub type OrchestratorMcpClientRequestId = String;

pub type OrchestratorMcpEnvironmentTarget = EnvironmentId;

pub type OrchestratorMcpModelSelection = ModelSelection;

pub type OrchestratorMcpSchedule = JsonText<ScheduledTaskUpsertSchedule>;

fn check_option_string(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank, Rule::Max(200)])?;
    }
    Ok(())
}

fn de_option_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_u64(v: &mut Option<u64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::SafeInt, Rule::Ge(0.0)])?;
    }
    Ok(())
}

fn de_option_u64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = <Option<u64>>::deserialize(d)?;
    check_option_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_2(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank, Rule::Max(120000)])?;
    }
    Ok(())
}

fn de_option_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_3(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank, Rule::Max(512)])?;
    }
    Ok(())
}

fn de_option_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_4(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank])?;
    }
    Ok(())
}

fn de_option_string_4<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_vec_orchestrator_mcp_create_thread_reque(
    v: &mut [OrchestratorMcpCreateThreadRequest],
) -> check::Checked {
    check::min_items(v.len(), 1)?;
    check::max_items(v.len(), 20)?;
    Ok(())
}

fn de_vec_orchestrator_mcp_create_thread_reque<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<OrchestratorMcpCreateThreadRequest>, D::Error> {
    let mut value = <Vec<OrchestratorMcpCreateThreadRequest>>::deserialize(d)?;
    check_vec_orchestrator_mcp_create_thread_reque(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_5(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank, Rule::Max(256)])?;
    }
    Ok(())
}

fn de_option_string_5<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_5(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(120000)])?;
    Ok(())
}

fn de_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_2(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Max(200000)])?;
    Ok(())
}

fn de_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn default_orchestrator_mcp_schedule_task_result_send_mode() -> ScheduledTaskSendMode {
    ScheduledTaskSendMode::Queue
}

fn de_null_default_scheduled_task_send_mode<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<ScheduledTaskSendMode, D::Error> {
    Ok(Option::deserialize(d)?
        .unwrap_or_else(default_orchestrator_mcp_schedule_task_result_send_mode))
}

fn check_string_3(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank])?;
    Ok(())
}

fn de_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_6(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(
            x0,
            &[
                Rule::Trim,
                Rule::NonBlank,
                Rule::Custom(custom::secret_request_url),
            ],
        )?;
    }
    Ok(())
}

fn de_option_string_6<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_6(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_vec_orchestrator_mcp_request_secr(
    v: &mut Option<Vec<OrchestratorMcpRequestSecretInputFieldsItem>>,
) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::min_items(x0.len(), 1)?;
        check::max_items(x0.len(), 8)?;
        custom::unique_field_names(x0.iter().map(|f| f.name.as_str()))?;
    }
    Ok(())
}

fn de_option_vec_orchestrator_mcp_request_secr<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<OrchestratorMcpRequestSecretInputFieldsItem>>, D::Error> {
    let mut value = <Option<Vec<OrchestratorMcpRequestSecretInputFieldsItem>>>::deserialize(d)?;
    check_option_vec_orchestrator_mcp_request_secr(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_7(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Custom(custom::non_empty)])?;
    }
    Ok(())
}

fn de_option_string_7<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_7(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_u64_2(v: &mut Option<u64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::SafeInt, Rule::Ge(1000.0), Rule::Le(3600000.0)])?;
    }
    Ok(())
}

fn de_option_u64_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = <Option<u64>>::deserialize(d)?;
    check_option_u64_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_4(v: &mut String) -> check::Checked {
    check::text(
        v,
        &[
            Rule::Trim,
            Rule::NonBlank,
            Rule::Pattern("^[A-Za-z][A-Za-z0-9_]{0,31}$"),
        ],
    )?;
    Ok(())
}

fn de_string_4<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_8(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Max(2000)])?;
    }
    Ok(())
}

fn de_option_string_8<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_8(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_u64(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(0.0)])?;
    Ok(())
}

fn de_u64<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_u64_2(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(1.0)])?;
    Ok(())
}

fn de_u64_2<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_5(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(512)])?;
    Ok(())
}

fn de_string_5<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_5(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_9(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::TrimAscii, Rule::NonBlank])?;
    }
    Ok(())
}

fn de_option_string_9<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_9(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_vec_orchestrator_mcp_thread_impor(
    v: &mut Option<Vec<OrchestratorMcpThreadImportInputSubagentBranchesItem>>,
) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::max_items(x0.len(), 500)?;
    }
    Ok(())
}

fn de_option_vec_orchestrator_mcp_thread_impor<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<OrchestratorMcpThreadImportInputSubagentBranchesItem>>, D::Error> {
    let mut value =
        <Option<Vec<OrchestratorMcpThreadImportInputSubagentBranchesItem>>>::deserialize(d)?;
    check_option_vec_orchestrator_mcp_thread_impor(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_vec_orchestrator_mcp_imported_message(
    v: &mut [OrchestratorMcpImportedMessage],
) -> check::Checked {
    check::max_items(v.len(), 2000)?;
    Ok(())
}

fn de_vec_orchestrator_mcp_imported_message<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<OrchestratorMcpImportedMessage>, D::Error> {
    let mut value = <Vec<OrchestratorMcpImportedMessage>>::deserialize(d)?;
    check_vec_orchestrator_mcp_imported_message(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_6(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(128)])?;
    Ok(())
}

fn de_string_6<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_6(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_7(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(256)])?;
    Ok(())
}

fn de_string_7<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_7(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_option_string_9_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::required(d)?;
    check_option_string_9(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_8(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(64)])?;
    Ok(())
}

fn de_string_8<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_8(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_9(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(255)])?;
    Ok(())
}

fn de_string_9<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_9(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_vec_orchestrator_mcp_thread_statu(
    v: &mut Option<Vec<OrchestratorMcpThreadStatus>>,
) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::max_items(x0.len(), 10)?;
    }
    Ok(())
}

fn de_option_vec_orchestrator_mcp_thread_statu<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<OrchestratorMcpThreadStatus>>, D::Error> {
    let mut value = <Option<Vec<OrchestratorMcpThreadStatus>>>::deserialize(d)?;
    check_option_vec_orchestrator_mcp_thread_statu(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_u64_3(v: &mut Option<u64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::SafeInt])?;
        *x0 = (*x0).min(100);
        check::int(*x0, &[Rule::SafeInt, Rule::Ge(1.0), Rule::Le(100.0)])?;
    }
    Ok(())
}

fn de_option_u64_3<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = <Option<u64>>::deserialize(d)?;
    check_option_u64_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_option_u64_4<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = de::required(d)?;
    check_option_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_i64(v: &mut Option<i64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::SafeInt, Rule::Ge(-1.0)])?;
    }
    Ok(())
}

fn de_option_i64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    let mut value = <Option<i64>>::deserialize(d)?;
    check_option_i64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_u64_4(v: &mut Option<u64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::SafeInt])?;
        *x0 = (*x0).min(50);
        check::int(*x0, &[Rule::SafeInt, Rule::Ge(1.0), Rule::Le(50.0)])?;
    }
    Ok(())
}

fn de_option_u64_4_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = <Option<u64>>::deserialize(d)?;
    check_option_u64_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_u64_5(v: &mut Option<u64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::SafeInt])?;
        *x0 = (*x0).min(20000);
        check::int(*x0, &[Rule::SafeInt, Rule::Ge(1.0), Rule::Le(20000.0)])?;
    }
    Ok(())
}

fn de_option_u64_5<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = <Option<u64>>::deserialize(d)?;
    check_option_u64_5(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_option_u64(v: &mut Option<Option<u64>>) -> check::Checked {
    if let Some(x0) = v.as_mut()
        && let Some(x1) = x0.as_mut()
    {
        check::int(*x1, &[Rule::SafeInt, Rule::Ge(0.0)])?;
    }
    Ok(())
}

fn de_option_option_u64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Option<u64>>, D::Error> {
    let mut value = de::some(d)?;
    check_option_option_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}
