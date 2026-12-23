//! Types of `packages/contracts/src/orchestrationV2.ts`.

use crate::check::{self, Rule};
use crate::custom;
use crate::de;
use crate::json;
use crate::lit;
use crate::wire;
#[allow(unused_imports)]
use crate::*;
use indexmap::IndexMap;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

string_enum! {
pub enum OrchestrationV2Actor {
User = "user",
Agent = "agent",
System = "system",
}
}

string_enum! {
pub enum OrchestrationV2ContextTransferType {
Fork = "fork",
ProviderHandoff = "provider_handoff",
MergeBack = "merge_back",
SubagentSpawn = "subagent_spawn",
SubagentResult = "subagent_result",
}
}

string_enum! {
pub enum OrchestrationV2CreationSource {
Web = "web",
Mobile = "mobile",
Mcp = "mcp",
Provider = "provider",
Server = "server",
}
}

string_enum! {
pub enum OrchestrationV2DelegatedCompletionTaskDeliveryState {
Pending = "pending",
Claimed = "claimed",
Acknowledged = "acknowledged",
Delivered = "delivered",
Disposed = "disposed",
}
}

string_enum! {
pub enum OrchestrationV2FileOperation {
Create = "create",
Edit = "edit",
Delete = "delete",
Move = "move",
}
}

string_enum! {
pub enum OrchestrationV2HandoffRequestStatus {
Pending = "pending",
Accepted = "accepted",
Declined = "declined",
Cancelled = "cancelled",
}
}

string_enum! {
pub enum OrchestrationV2IdleCompaction {
BeforeCacheExpires = "beforeCacheExpires",
OnReturn = "onReturn",
}
}

string_enum! {
pub enum OrchestrationV2LinkRequestStatus {
Pending = "pending",
Linked = "linked",
Declined = "declined",
Cancelled = "cancelled",
Failed = "failed",
}
}

string_enum! {
pub enum OrchestrationV2NativeRefStrength {
Strong = "strong",
Weak = "weak",
None = "none",
}
}

string_enum! {
pub enum OrchestrationV2ProviderFailureClass {
UsageLimit = "usage_limit",
ProviderError = "provider_error",
TransportError = "transport_error",
PermissionError = "permission_error",
ValidationError = "validation_error",
Unknown = "unknown",
}
}

string_enum! {
pub enum OrchestrationV2ProviderGoalStatus {
Active = "active",
Paused = "paused",
Blocked = "blocked",
UsageLimited = "usage_limited",
BudgetLimited = "budget_limited",
Complete = "complete",
}
}

string_enum! {
pub enum OrchestrationV2RunStatus {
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

string_enum! {
pub enum OrchestrationV2SecretRequestStatus {
Pending = "pending",
Saved = "saved",
Declined = "declined",
Cancelled = "cancelled",
}
}

string_enum! {
pub enum OrchestrationV2ShellThreadStatus {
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

string_enum! {
pub enum OrchestrationV2ThreadHistoryOrigin {
Native = "native",
V1Import = "v1_import",
}
}

string_enum! {
pub enum OrchestrationV2TurnItemStatus {
Idle = "idle",
Pending = "pending",
Running = "running",
Waiting = "waiting",
Completed = "completed",
Failed = "failed",
Cancelled = "cancelled",
Interrupted = "interrupted",
}
}

string_enum! {
pub enum OrchestrationV2UserMessageInputIntent {
TurnStart = "turn_start",
QueuedTurn = "queued_turn",
Steer = "steer",
PromotedQueuedToSteer = "promoted_queued_to_steer",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandNotificationSource {
    pub kind: lit::Command,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub command_count: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DelegatedTaskNotificationSource {
    pub kind: lit::DelegatedTask,
    pub task_ids: Vec<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub child_thread_id: Option<ThreadId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadOpens {
    #[serde(serialize_with = "json::numbers")]
    pub opened_at: f64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "json::numbers"
    )]
    pub scored_at: Option<f64>,
    #[serde(deserialize_with = "de_f64", serialize_with = "json::numbers")]
    pub score: f64,
    #[serde(deserialize_with = "de_vec_orchestration_v2_thread_opens_picks_")]
    pub picks: Vec<OrchestrationV2ThreadOpensPicksItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadOpensPicksItem {
    #[serde(deserialize_with = "de_string")]
    pub query: String,
    #[serde(serialize_with = "json::numbers")]
    pub at: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorNotificationSource {
    pub kind: lit::Monitor,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull_request: Option<MonitorNotificationSourcePullRequest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub other_pull_requests: Option<Vec<MonitorNotificationSourcePullRequest>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorNotificationSourcePullRequest {
    #[serde(deserialize_with = "de_string_2")]
    pub host: String,
    #[serde(deserialize_with = "de_string_2")]
    pub repository: String,
    #[serde(deserialize_with = "de_u64")]
    pub number: u64,
    pub watch_started_at: String,
    #[serde(deserialize_with = "de_option_string")]
    pub head_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watch_ended: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<MonitorNotificationSourcePullRequestSection>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorNotificationSourcePullRequestSection {
    pub text: String,
    pub outcome: MonitorNotificationSourcePullRequestSectionOutcome,
    #[serde(deserialize_with = "de_string_2")]
    pub summary: String,
}

string_enum! {
pub enum MonitorNotificationSourcePullRequestSectionOutcome {
Completed = "completed",
Failed = "failed",
Cancelled = "cancelled",
Updated = "updated",
Unknown = "unknown",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationGetWorkflowScriptError {
    #[serde(rename = "_tag")]
    pub tag: lit::OrchestrationGetWorkflowScriptError,
    pub reason: OrchestrationGetWorkflowScriptErrorReason,
    pub script_path: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub cause: Option<Value>,
}

string_enum! {
pub enum OrchestrationGetWorkflowScriptErrorReason {
InvalidPath = "invalid-path",
RootUnavailable = "root-unavailable",
NotFound = "not-found",
OutsideRoot = "outside-root",
NotJs = "not-js",
NotRegularFile = "not-regular-file",
ChangedDuringRead = "changed-during-read",
ReadFailed = "read-failed",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2AppThread {
    pub created_by: OrchestrationV2Actor,
    pub creation_source: OrchestrationV2CreationSource,
    pub id: ThreadId,
    pub project_id: ProjectId,
    #[serde(deserialize_with = "de_string_2")]
    pub title: String,
    pub provider_instance_id: ProviderInstanceId,
    pub model_selection: ModelSelection,
    pub runtime_mode: RuntimeMode,
    pub interaction_mode: ProviderInteractionMode,
    #[serde(deserialize_with = "de_option_string_2")]
    pub branch: Option<String>,
    #[serde(deserialize_with = "de_option_string_3")]
    pub worktree_path: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub linked_pull_request: Option<Option<ThreadLinkedPullRequest>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull_requests: Option<Vec<ThreadPullRequestLink>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub branch_pull_request: Option<Option<ThreadLinkedPullRequest>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issues: Option<Vec<ThreadIssueLink>>,
    #[serde(deserialize_with = "de::required")]
    pub active_provider_thread_id: Option<ProviderThreadId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_origin: Option<OrchestrationV2ThreadHistoryOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_origin: Option<OrchestrationV2LinkOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegated_from: Option<OrchestrationV2DelegatedFrom>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launched_from: Option<OrchestrationV2ThreadReference>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow_run: Option<OrchestrationV2WorkflowOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff: Option<OrchestrationV2ThreadHandoff>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_string"
    )]
    pub moved_subagent_branches: Option<Vec<String>>,
    pub lineage: OrchestrationV2AppThreadLineage,
    #[serde(deserialize_with = "de::required")]
    pub forked_from: Option<OrchestrationV2AppThreadForkedFrom>,
    pub created_at: DateTimeUtc,
    pub updated_at: DateTimeUtc,
    #[serde(deserialize_with = "de::required")]
    pub archived_at: Option<DateTimeUtc>,
    #[serde(default)]
    pub settled_override: Option<OrchestrationV2AppThreadSettledOverride>,
    #[serde(default)]
    pub settled_at: Option<DateTimeUtc>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub unsettled_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub snoozed_until: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub snoozed_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub last_snooze_wake_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub limit_recovery: Option<Option<OrchestrationV2LimitRecovery>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub pinned_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub auto_settle_disabled_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_string"
    )]
    pub pin_order_key: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_string"
    )]
    pub active_order_key: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub active_order_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub tags: Option<StoredThreadTags>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub group: Option<Option<ThreadGroup>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_overrides: Option<ThreadToolOverrides>,
    #[serde(default)]
    pub last_visited_at: Option<DateTimeUtc>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_lenient_option_option_orchestration_v2_thread_op"
    )]
    pub opens: Option<Option<OrchestrationV2ThreadOpens>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub title_regeneration: Option<Option<OrchestrationV2AppThreadTitleRegeneration>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub last_title_regeneration: Option<Option<OrchestrationV2AppThreadLastTitleRegeneration>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_renamed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rollback_request_id: Option<CommandId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub rollback_failure: Option<Option<OrchestrationV2AppThreadRollbackFailure>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub rollback_unrestored: Option<Option<OrchestrationV2AppThreadRollbackUnrestored>>,
    #[serde(deserialize_with = "de::required")]
    pub deleted_at: Option<DateTimeUtc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2LinkOrigin {
    #[serde(deserialize_with = "de_string_2")]
    pub session_id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access: Option<AuthMcpClientAccess>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adopted: Option<lit::True>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DelegatedFrom {
    pub environment_id: EnvironmentId,
    pub thread_id: ThreadId,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadReference {
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment_id: Option<EnvironmentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2WorkflowOrigin {
    pub environment_id: EnvironmentId,
    #[serde(deserialize_with = "de_string_2")]
    pub run_id: String,
    #[serde(deserialize_with = "de_string_2")]
    pub workflow: String,
    #[serde(deserialize_with = "de_string_2")]
    pub step: String,
}

tagged_union! {
pub enum OrchestrationV2ThreadHandoff: "state" {
Pending(OrchestrationV2ThreadHandoffPending) = Some("pending"),
Departing(Box<OrchestrationV2ThreadHandoffDeparting>) = Some("departing"),
Departed(OrchestrationV2ThreadHandoffDeparted) = Some("departed"),
Failed(OrchestrationV2ThreadHandoffFailed) = Some("failed"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadHandoffPending {
    pub state: lit::Pending,
    #[serde(deserialize_with = "de_string_2")]
    pub handoff_id: String,
    pub environment_id: EnvironmentId,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<ProjectId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation_prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepted_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadHandoffDeparting {
    pub state: lit::Departing,
    #[serde(deserialize_with = "de_string_2")]
    pub handoff_id: String,
    pub environment_id: EnvironmentId,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<ProjectId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation_prompt: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub confirming_import: Option<lit::True>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub sent_bundle: Option<OrchestrationV2ThreadHandoffDepartingSentBundle>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_4"
    )]
    pub sent_scratch: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadHandoffDepartingSentBundle {
    #[serde(deserialize_with = "de_string_3")]
    pub attachment_id: String,
    #[serde(deserialize_with = "de_option_string_2")]
    pub branch: Option<String>,
    #[serde(deserialize_with = "de_string_4")]
    pub tip: String,
    #[serde(deserialize_with = "de_string_4")]
    pub snapshot: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadHandoffDeparted {
    pub state: lit::Departed,
    #[serde(deserialize_with = "de_string_2")]
    pub handoff_id: String,
    pub environment_id: EnvironmentId,
    pub label: String,
    pub thread_id: ThreadId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadHandoffFailed {
    pub state: lit::Failed2,
    #[serde(deserialize_with = "de_string_2")]
    pub handoff_id: String,
    pub environment_id: EnvironmentId,
    pub label: String,
    pub last_error: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2AppThreadLineage {
    #[serde(deserialize_with = "de::required")]
    pub parent_thread_id: Option<ThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub relationship_to_parent: Option<OrchestrationV2AppThreadLineageRelationshipToParent>,
    pub root_thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side_chat: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side_chat_context_thread_id: Option<ThreadId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow_step: Option<bool>,
}

string_enum! {
pub enum OrchestrationV2AppThreadLineageRelationshipToParent {
Fork = "fork",
Subagent = "subagent",
}
}

tagged_union! {
pub enum OrchestrationV2AppThreadForkedFrom: "type" {
Run(OrchestrationV2AppThreadForkedFromRun) = Some("run"),
Node(OrchestrationV2AppThreadForkedFromNode) = Some("node"),
ProviderThread(OrchestrationV2AppThreadForkedFromProviderThread) = Some("provider_thread"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2AppThreadForkedFromRun {
    pub r#type: lit::Run,
    pub thread_id: ThreadId,
    pub run_id: RunId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2AppThreadForkedFromNode {
    pub r#type: lit::Node,
    pub node_id: NodeId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2AppThreadForkedFromProviderThread {
    pub r#type: lit::ProviderThread,
    pub provider_thread_id: ProviderThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_turn_id: Option<ProviderTurnId>,
}

string_enum! {
pub enum OrchestrationV2AppThreadSettledOverride {
Settled = "settled",
Active = "active",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2LimitRecovery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<CommandId>,
    pub run_id: RunId,
    pub reset_at: String,
    pub auto_resume: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snooze: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadGroup {
    #[serde(deserialize_with = "de_string_5")]
    pub id: String,
    #[serde(deserialize_with = "de_string_6")]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<ProjectIconOverride>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2AppThreadTitleRegeneration {
    pub request_id: CommandId,
    pub started_at: DateTimeUtc,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2AppThreadLastTitleRegeneration {
    pub status: ThreadTitleRegenerationStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    pub request_id: CommandId,
    pub completed_at: DateTimeUtc,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2AppThreadRollbackFailure {
    pub request_id: CommandId,
    #[serde(deserialize_with = "de_string_2")]
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2AppThreadRollbackUnrestored {
    pub request_id: CommandId,
    #[serde(deserialize_with = "de_vec_string")]
    pub repositories: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2AppThreadJson {
    pub created_by: OrchestrationV2Actor,
    pub creation_source: OrchestrationV2CreationSource,
    pub id: ThreadId,
    pub project_id: ProjectId,
    #[serde(deserialize_with = "de_string_2")]
    pub title: String,
    pub provider_instance_id: ProviderInstanceId,
    pub model_selection: ModelSelection,
    pub runtime_mode: RuntimeMode,
    pub interaction_mode: ProviderInteractionMode,
    #[serde(deserialize_with = "de_option_string_2")]
    pub branch: Option<String>,
    #[serde(deserialize_with = "de_option_string_3")]
    pub worktree_path: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub linked_pull_request: Option<Option<ThreadLinkedPullRequest>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull_requests: Option<Vec<ThreadPullRequestLink>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub branch_pull_request: Option<Option<ThreadLinkedPullRequest>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issues: Option<Vec<ThreadIssueLink>>,
    #[serde(deserialize_with = "de::required")]
    pub active_provider_thread_id: Option<ProviderThreadId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_origin: Option<OrchestrationV2ThreadHistoryOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_origin: Option<OrchestrationV2LinkOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegated_from: Option<OrchestrationV2DelegatedFrom>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launched_from: Option<OrchestrationV2ThreadReference>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow_run: Option<OrchestrationV2WorkflowOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff: Option<OrchestrationV2ThreadHandoff>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_string"
    )]
    pub moved_subagent_branches: Option<Vec<String>>,
    pub lineage: OrchestrationV2AppThreadLineage,
    #[serde(deserialize_with = "de::required")]
    pub forked_from: Option<OrchestrationV2AppThreadForkedFrom>,
    pub created_at: DateTimeUtc,
    pub updated_at: DateTimeUtc,
    #[serde(deserialize_with = "de::required")]
    pub archived_at: Option<DateTimeUtc>,
    #[serde(default)]
    pub settled_override: Option<OrchestrationV2AppThreadSettledOverride>,
    #[serde(default)]
    pub settled_at: Option<DateTimeUtc>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub unsettled_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub snoozed_until: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub snoozed_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub last_snooze_wake_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub limit_recovery: Option<Option<OrchestrationV2LimitRecovery>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub pinned_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub auto_settle_disabled_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_string"
    )]
    pub pin_order_key: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_string"
    )]
    pub active_order_key: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub active_order_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub tags: Option<StoredThreadTags>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub group: Option<Option<ThreadGroup>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_overrides: Option<ThreadToolOverrides>,
    #[serde(default)]
    pub last_visited_at: Option<DateTimeUtc>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_lenient_option_option_orchestration_v2_thread_op"
    )]
    pub opens: Option<Option<OrchestrationV2ThreadOpens>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub title_regeneration: Option<Option<OrchestrationV2AppThreadJsonTitleRegeneration>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub last_title_regeneration: Option<Option<OrchestrationV2AppThreadJsonLastTitleRegeneration>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_renamed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rollback_request_id: Option<CommandId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub rollback_failure: Option<Option<OrchestrationV2AppThreadRollbackFailure>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub rollback_unrestored: Option<Option<OrchestrationV2AppThreadRollbackUnrestored>>,
    #[serde(deserialize_with = "de::required")]
    pub deleted_at: Option<DateTimeUtc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2AppThreadJsonTitleRegeneration {
    pub request_id: CommandId,
    pub started_at: DateTimeUtc,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2AppThreadJsonLastTitleRegeneration {
    pub status: ThreadTitleRegenerationStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    pub request_id: CommandId,
    pub completed_at: DateTimeUtc,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ApprovalCapabilities {
    pub supports_command_approval: bool,
    pub supports_file_read_approval: bool,
    pub supports_file_change_approval: bool,
    pub supports_apply_patch_approval: bool,
    pub approvals_have_native_request_ids: bool,
    pub approval_callbacks_are_live_only: bool,
    pub approvals_can_originate_from_subagents: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self")]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ArchivedShellSnapshot {
    #[serde(deserialize_with = "de_u64")]
    pub schema_version: u64,
    #[serde(deserialize_with = "de_u64_2")]
    pub snapshot_sequence: u64,
    pub projects: Vec<OrchestrationProjectShell>,
    pub threads: Vec<OrchestrationV2ThreadShell>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub compact_shell: Option<lit::True>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub id_table: Option<lit::True>,
}
wire_form!(
    OrchestrationV2ArchivedShellSnapshot,
    wire::ARCHIVED_SHELL_SNAPSHOT
);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadShell {
    pub created_by: OrchestrationV2Actor,
    pub creation_source: OrchestrationV2CreationSource,
    pub id: ThreadId,
    pub project_id: ProjectId,
    pub title: String,
    pub provider_instance_id: ProviderInstanceId,
    pub model_selection: ModelSelection,
    pub runtime_mode: RuntimeMode,
    pub interaction_mode: ProviderInteractionMode,
    #[serde(deserialize_with = "de_option_string_2")]
    pub branch: Option<String>,
    #[serde(deserialize_with = "de_option_string_3")]
    pub worktree_path: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub linked_pull_request: Option<Option<ThreadLinkedPullRequest>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull_requests: Option<Vec<ThreadPullRequestLink>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub branch_pull_request: Option<Option<ThreadLinkedPullRequest>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issues: Option<Vec<ThreadIssueLink>>,
    pub lineage: OrchestrationV2AppThreadLineage,
    #[serde(deserialize_with = "de::required")]
    pub forked_from: Option<Option<OrchestrationV2AppThreadForkedFrom>>,
    #[serde(deserialize_with = "de::required")]
    pub active_provider_thread_id: Option<ProviderThreadId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_origin: Option<OrchestrationV2ThreadHistoryOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_origin: Option<OrchestrationV2LinkOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegated_from: Option<OrchestrationV2DelegatedFrom>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow_run: Option<OrchestrationV2WorkflowOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff: Option<OrchestrationV2ThreadHandoff>,
    #[serde(deserialize_with = "de::required")]
    pub latest_run_id: Option<RunId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub latest_run_requested_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub latest_run_started_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub latest_run_completed_at: Option<Option<DateTimeUtc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_run_stop_requested: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_run_background_wake: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_run_quiet: Option<bool>,
    #[serde(deserialize_with = "de::required")]
    pub active_run_id: Option<RunId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub activity_run_started_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub activity_run_status: Option<Option<OrchestrationV2ThreadShellActivityRunStatus>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_on_thread_wait: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff_blocked: Option<lit::True>,
    pub status: OrchestrationV2ShellThreadStatus,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub last_error: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub last_error_class: Option<Option<OrchestrationV2ProviderFailureClass>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub last_error_code: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub usage_limit_reset_at: Option<Option<String>>,
    #[serde(deserialize_with = "de::required")]
    pub pending_runtime_request: Option<OrchestrationV2PendingRuntimeRequestSummary>,
    #[serde(deserialize_with = "de::required")]
    pub latest_visible_message: Option<OrchestrationV2LatestVisibleMessageSummary>,
    #[serde(deserialize_with = "de::required")]
    pub latest_user_message_at: Option<DateTimeUtc>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub latest_user_authored_message_at: Option<Option<DateTimeUtc>>,
    pub has_actionable_proposed_plan: bool,
    #[serde(
        default,
        deserialize_with = "de_null_default_vec_orchestration_v2_pending_background_"
    )]
    pub pending_background_tasks: Vec<OrchestrationV2PendingBackgroundTask>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub running_subagent_count: Option<u64>,
    #[serde(default, deserialize_with = "de_null_default_vec_provider_instance_id")]
    pub provider_instance_history: Vec<ProviderInstanceId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub goal: Option<Option<OrchestrationV2ProviderGoal>>,
    #[serde(deserialize_with = "de_u64_2")]
    pub item_count: u64,
    #[serde(deserialize_with = "de_u64_2")]
    pub visible_item_count: u64,
    pub created_at: DateTimeUtc,
    pub updated_at: DateTimeUtc,
    #[serde(deserialize_with = "de::required")]
    pub archived_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub settled_override: Option<OrchestrationV2AppThreadSettledOverride>,
    #[serde(deserialize_with = "de::required")]
    pub settled_at: Option<DateTimeUtc>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub unsettled_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub snoozed_until: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub snoozed_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub limit_recovery: Option<Option<OrchestrationV2LimitRecovery>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub pinned_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub auto_settle_disabled_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_string"
    )]
    pub pin_order_key: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_string"
    )]
    pub active_order_key: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub active_order_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub tags: Option<StoredThreadTags>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub group: Option<Option<ThreadGroup>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_overrides: Option<ThreadToolOverrides>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub last_visited_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_lenient_option_option_orchestration_v2_thread_op"
    )]
    pub opens: Option<Option<OrchestrationV2ThreadOpens>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub title_regeneration: Option<Option<OrchestrationV2ThreadShellTitleRegeneration>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub last_title_regeneration: Option<Option<OrchestrationV2AppThreadLastTitleRegeneration>>,
    #[serde(deserialize_with = "de::required")]
    pub deleted_at: Option<DateTimeUtc>,
}

string_enum! {
pub enum OrchestrationV2ThreadShellActivityRunStatus {
Preparing = "preparing",
Starting = "starting",
Running = "running",
Waiting = "waiting",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2PendingRuntimeRequestSummary {
    pub id: RuntimeRequestId,
    pub kind: OrchestrationV2PendingRuntimeRequestSummaryKind,
    pub created_at: DateTimeUtc,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocking: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_only: Option<bool>,
}

string_enum! {
pub enum OrchestrationV2PendingRuntimeRequestSummaryKind {
Command = "command",
FileRead = "file-read",
FileChange = "file-change",
McpElicitation = "mcp-elicitation",
Permission = "permission",
DynamicToolCall = "dynamic_tool_call",
UserInput = "user_input",
AuthRefresh = "auth_refresh",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2LatestVisibleMessageSummary {
    pub id: MessageId,
    pub role: OrchestrationV2LatestVisibleMessageSummaryRole,
    pub text: String,
    pub updated_at: DateTimeUtc,
}

string_enum! {
pub enum OrchestrationV2LatestVisibleMessageSummaryRole {
User = "user",
Assistant = "assistant",
System = "system",
}
}

tagged_union! {
pub enum OrchestrationV2PendingBackgroundTask: "kind" {
Subagent(Box<OrchestrationV2PendingBackgroundTaskSubagent>) = Some("subagent"),
Command(Box<OrchestrationV2PendingBackgroundTaskCommand>) = Some("command"),
Monitor(Box<OrchestrationV2PendingBackgroundTaskMonitor>) = Some("monitor"),
BackgroundTask(Box<OrchestrationV2PendingBackgroundTaskBackgroundTask>) = Some("background_task"),
}
fallback custom::orchestration_v2_pending_background_task_fallback;
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2PendingBackgroundTaskSubagent {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_id: Option<TurnItemId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_thread_id: Option<ThreadId>,
    #[serde(deserialize_with = "de_string_2")]
    pub task_id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub description: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub parent_task_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub native_item_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub awaited: Option<lit::True>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs_user_action: Option<lit::True>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs_user_action_at: Option<String>,
    pub kind: lit::Subagent,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub child_thread_id: Option<ThreadId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2PendingBackgroundTaskCommand {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_id: Option<TurnItemId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_thread_id: Option<ThreadId>,
    #[serde(deserialize_with = "de_string_2")]
    pub task_id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub description: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub parent_task_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub native_item_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub awaited: Option<lit::True>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs_user_action: Option<lit::True>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs_user_action_at: Option<String>,
    pub kind: lit::Command,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2PendingBackgroundTaskMonitor {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_id: Option<TurnItemId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_thread_id: Option<ThreadId>,
    #[serde(deserialize_with = "de_string_2")]
    pub task_id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub description: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub parent_task_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub native_item_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub awaited: Option<lit::True>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs_user_action: Option<lit::True>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs_user_action_at: Option<String>,
    pub kind: lit::Monitor,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2PendingBackgroundTaskBackgroundTask {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_id: Option<TurnItemId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_thread_id: Option<ThreadId>,
    #[serde(deserialize_with = "de_string_2")]
    pub task_id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub description: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub parent_task_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub native_item_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub awaited: Option<lit::True>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs_user_action: Option<lit::True>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs_user_action_at: Option<String>,
    pub kind: lit::BackgroundTask,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ProviderGoal {
    #[serde(deserialize_with = "de_string_2")]
    pub objective: String,
    pub status: OrchestrationV2ProviderGoalStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_on_wake: Option<lit::True>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub tokens_used: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_u64"
    )]
    pub token_budget: Option<Option<u64>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub time_used_seconds: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub checks: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_check: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadShellTitleRegeneration {
    pub request_id: CommandId,
    pub started_at: DateTimeUtc,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2Checkpoint {
    pub id: CheckpointId,
    pub thread_id: ThreadId,
    pub scope_id: CheckpointScopeId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    pub node_id: NodeId,
    #[serde(deserialize_with = "de::required")]
    pub parent_checkpoint_id: Option<CheckpointId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal_within_scope: u64,
    #[serde(deserialize_with = "de_option_u64_3")]
    pub app_run_ordinal: Option<u64>,
    pub r#ref: CheckpointRef,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_only: Option<lit::True>,
    pub status: OrchestrationV2CheckpointStatus,
    pub files: Vec<OrchestrationV2CheckpointFileSummary>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub files_total: Option<OrchestrationV2CheckpointFileTotals>,
    pub captured_at: DateTimeUtc,
}

string_enum! {
pub enum OrchestrationV2CheckpointStatus {
Ready = "ready",
Missing = "missing",
Error = "error",
Stale = "stale",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CheckpointFileSummary {
    #[serde(deserialize_with = "de_string_7")]
    pub path: String,
    #[serde(deserialize_with = "de_string_2")]
    pub kind: String,
    #[serde(deserialize_with = "de_u64_2")]
    pub additions: u64,
    #[serde(deserialize_with = "de_u64_2")]
    pub deletions: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CheckpointFileTotals {
    #[serde(deserialize_with = "de_u64_2")]
    pub count: u64,
    #[serde(deserialize_with = "de_u64_2")]
    pub additions: u64,
    #[serde(deserialize_with = "de_u64_2")]
    pub deletions: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CheckpointCapabilities {
    pub app_can_checkpoint_filesystem: bool,
    pub supports_nested_checkpoint_scopes: bool,
    pub provider_can_rollback_conversation: bool,
    pub provider_rollback_returns_snapshot: bool,
    pub provider_can_read_conversation_snapshot: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CheckpointJson {
    pub id: CheckpointId,
    pub thread_id: ThreadId,
    pub scope_id: CheckpointScopeId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    pub node_id: NodeId,
    #[serde(deserialize_with = "de::required")]
    pub parent_checkpoint_id: Option<CheckpointId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal_within_scope: u64,
    #[serde(deserialize_with = "de_option_u64_3")]
    pub app_run_ordinal: Option<u64>,
    pub r#ref: CheckpointRef,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_only: Option<lit::True>,
    pub status: OrchestrationV2CheckpointStatus,
    pub files: Vec<OrchestrationV2CheckpointFileSummary>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub files_total: Option<OrchestrationV2CheckpointFileTotals>,
    pub captured_at: DateTimeUtc,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CheckpointRollbackRequest {
    pub scope_id: CheckpointScopeId,
    pub checkpoint_id: CheckpointId,
    pub requested_at: DateTimeUtc,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CheckpointRollbackRequestJson {
    pub scope_id: CheckpointScopeId,
    pub checkpoint_id: CheckpointId,
    pub requested_at: DateTimeUtc,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CheckpointScope {
    pub id: CheckpointScopeId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    pub node_id: NodeId,
    #[serde(deserialize_with = "de::required")]
    pub parent_scope_id: Option<CheckpointScopeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    pub kind: OrchestrationV2CheckpointScopeKind,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal_within_parent: u64,
    pub advances_app_run_count: bool,
    #[serde(deserialize_with = "de_string_8")]
    pub cwd: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_6"
    )]
    pub label: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_3_2"
    )]
    pub repository_path: Option<String>,
    pub created_at: DateTimeUtc,
}

string_enum! {
pub enum OrchestrationV2CheckpointScopeKind {
RootRun = "root_run",
Subagent = "subagent",
Tool = "tool",
ProviderThread = "provider_thread",
Manual = "manual",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CheckpointScopeJson {
    pub id: CheckpointScopeId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    pub node_id: NodeId,
    #[serde(deserialize_with = "de::required")]
    pub parent_scope_id: Option<CheckpointScopeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    pub kind: OrchestrationV2CheckpointScopeKind,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal_within_parent: u64,
    pub advances_app_run_count: bool,
    #[serde(deserialize_with = "de_string_8")]
    pub cwd: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_6"
    )]
    pub label: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_3_2"
    )]
    pub repository_path: Option<String>,
    pub created_at: DateTimeUtc,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CheckpointUnavailableError {
    #[serde(rename = "_tag")]
    pub tag: lit::OrchestrationV2CheckpointUnavailableError,
    pub thread_id: ThreadId,
    pub target: String,
}

tagged_union! {
pub enum OrchestrationV2Command: "type" {
ThreadStop(OrchestrationV2CommandThreadStop) = Some("thread.stop"),
ThreadCreate(Box<OrchestrationV2CommandThreadCreate>) = Some("thread.create"),
ThreadArchive(OrchestrationV2CommandThreadArchive) = Some("thread.archive"),
ThreadUnarchive(OrchestrationV2CommandThreadUnarchive) = Some("thread.unarchive"),
ThreadDelete(OrchestrationV2CommandThreadDelete) = Some("thread.delete"),
ThreadSettle(OrchestrationV2CommandThreadSettle) = Some("thread.settle"),
ThreadAutoSettle(OrchestrationV2CommandThreadAutoSettle) = Some("thread.auto-settle"),
ThreadUnsettle(OrchestrationV2CommandThreadUnsettle) = Some("thread.unsettle"),
ThreadSnooze(OrchestrationV2CommandThreadSnooze) = Some("thread.snooze"),
ThreadUnsnooze(OrchestrationV2CommandThreadUnsnooze) = Some("thread.unsnooze"),
ThreadAutoSettleSet(OrchestrationV2CommandThreadAutoSettleSet) = Some("thread.auto-settle.set"),
ThreadPin(OrchestrationV2CommandThreadPin) = Some("thread.pin"),
ThreadUnpin(OrchestrationV2CommandThreadUnpin) = Some("thread.unpin"),
ThreadTagSet(OrchestrationV2CommandThreadTagSet) = Some("thread.tag.set"),
ThreadGroupSet(Box<OrchestrationV2CommandThreadGroupSet>) = Some("thread.group.set"),
ThreadToolOverridesSet(OrchestrationV2CommandThreadToolOverridesSet) = Some("thread.tool-overrides.set"),
ThreadPinReorder(OrchestrationV2CommandThreadPinReorder) = Some("thread.pin.reorder"),
ThreadActiveReorder(OrchestrationV2CommandThreadActiveReorder) = Some("thread.active.reorder"),
ThreadVisit(OrchestrationV2CommandThreadVisit) = Some("thread.visit"),
ThreadMarkUnread(OrchestrationV2CommandThreadMarkUnread) = Some("thread.mark-unread"),
ThreadMetadataUpdate(Box<OrchestrationV2CommandThreadMetadataUpdate>) = Some("thread.metadata.update"),
ThreadPullRequestLink(OrchestrationV2CommandThreadPullRequestLink) = Some("thread.pull-request.link"),
ThreadPullRequestUnlink(OrchestrationV2CommandThreadPullRequestUnlink) = Some("thread.pull-request.unlink"),
ThreadPullRequestLinkSync(Box<OrchestrationV2CommandThreadPullRequestLinkSync>) = Some("thread.pull-request-link.sync"),
ThreadIssueLink(Box<OrchestrationV2CommandThreadIssueLink>) = Some("thread.issue.link"),
ThreadIssueUnlink(OrchestrationV2CommandThreadIssueUnlink) = Some("thread.issue.unlink"),
ThreadPullRequestWatch(Box<OrchestrationV2CommandThreadPullRequestWatch>) = Some("thread.pull-request.watch"),
ThreadPullRequestSync(Box<OrchestrationV2CommandThreadPullRequestSync>) = Some("thread.pull-request.sync"),
ThreadTitleRegenerationComplete(OrchestrationV2CommandThreadTitleRegenerationComplete) = Some("thread.title.regeneration.complete"),
ThreadRuntimeModeSet(OrchestrationV2CommandThreadRuntimeModeSet) = Some("thread.runtime-mode.set"),
ThreadInteractionModeSet(OrchestrationV2CommandThreadInteractionModeSet) = Some("thread.interaction-mode.set"),
ThreadModelSelectionSet(OrchestrationV2CommandThreadModelSelectionSet) = Some("thread.model-selection.set"),
ProviderSessionDetach(OrchestrationV2CommandProviderSessionDetach) = Some("provider-session.detach"),
MessageDispatch(Box<OrchestrationV2CommandMessageDispatch>) = Some("message.dispatch"),
PreparedRunRelease(OrchestrationV2CommandPreparedRunRelease) = Some("prepared-run.release"),
NotificationDeliveryAccept(OrchestrationV2CommandNotificationDeliveryAccept) = Some("notification.delivery.accept"),
PreparedRunProgress(OrchestrationV2CommandPreparedRunProgress) = Some("prepared-run.progress"),
PreparedRunFail(OrchestrationV2CommandPreparedRunFail) = Some("prepared-run.fail"),
PreparedRunRetry(OrchestrationV2CommandPreparedRunRetry) = Some("prepared-run.retry"),
SubagentStop(OrchestrationV2CommandSubagentStop) = Some("subagent.stop"),
RunInterrupt(OrchestrationV2CommandRunInterrupt) = Some("run.interrupt"),
QueuedMessagePromoteToSteer(OrchestrationV2CommandQueuedMessagePromoteToSteer) = Some("queued-message.promote-to-steer"),
QueueResume(OrchestrationV2CommandQueueResume) = Some("queue.resume"),
QueuedRunStart(OrchestrationV2CommandQueuedRunStart) = Some("queued-run.start"),
QueuedRunReorder(OrchestrationV2CommandQueuedRunReorder) = Some("queued-run.reorder"),
QueuedRunCancel(OrchestrationV2CommandQueuedRunCancel) = Some("queued-run.cancel"),
QueuedRunEdit(Box<OrchestrationV2CommandQueuedRunEdit>) = Some("queued-run.edit"),
RuntimeRequestRespond(Box<OrchestrationV2CommandRuntimeRequestRespond>) = Some("runtime-request.respond"),
ThreadUserInputDismiss(OrchestrationV2CommandThreadUserInputDismiss) = Some("thread.user-input.dismiss"),
CheckpointRollback(OrchestrationV2CommandCheckpointRollback) = Some("checkpoint.rollback"),
ThreadFork(OrchestrationV2CommandThreadFork) = Some("thread.fork"),
ThreadMergeBack(OrchestrationV2CommandThreadMergeBack) = Some("thread.merge_back"),
DelegatedTaskRequest(Box<OrchestrationV2CommandDelegatedTaskRequest>) = Some("delegated_task.request"),
DelegatedTaskWakePolicy(OrchestrationV2CommandDelegatedTaskWakePolicy) = Some("delegated_task.wake-policy"),
DelegatedTaskCompletionDeliveryAcknowledge(OrchestrationV2CommandDelegatedTaskCompletionDeliveryAcknowledge) = Some("delegated_task.completion-delivery.acknowledge"),
DelegatedTaskCompletionDeliveryDispose(OrchestrationV2CommandDelegatedTaskCompletionDeliveryDispose) = Some("delegated_task.completion-delivery.dispose"),
ThreadCreatedRecord(OrchestrationV2CommandThreadCreatedRecord) = Some("thread.created.record"),
ProviderSwitch(OrchestrationV2CommandProviderSwitch) = Some("provider.switch"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadStop {
    pub r#type: lit::ThreadStop,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped_by: Option<OrchestrationV2ThreadReference>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_delegated_tasks: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadCreate {
    pub r#type: lit::ThreadCreate,
    pub created_by: OrchestrationV2Actor,
    pub creation_source: OrchestrationV2CreationSource,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    pub project_id: ProjectId,
    #[serde(deserialize_with = "de_string_2")]
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_renamed: Option<bool>,
    pub model_selection: ModelSelection,
    pub runtime_mode: RuntimeMode,
    pub interaction_mode: ProviderInteractionMode,
    #[serde(deserialize_with = "de_option_string_2")]
    pub branch: Option<String>,
    #[serde(deserialize_with = "de_option_string")]
    pub worktree_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_overrides: Option<ThreadToolOverrides>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_pull_request: Option<OrchestrationV2CommandThreadCreateReviewPullRequest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<ThreadGroup>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_origin: Option<OrchestrationV2LinkOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegated_from: Option<OrchestrationV2DelegatedFrom>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launched_from: Option<OrchestrationV2ThreadReference>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow_run: Option<OrchestrationV2WorkflowOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imported_native_thread: Option<OrchestrationV2CommandThreadCreateImportedNativeThread>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_message: Option<OrchestrationV2CommandThreadCreateInitialMessage>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadCreateReviewPullRequest {
    #[serde(deserialize_with = "de_string_2")]
    pub host: String,
    #[serde(deserialize_with = "de_string_2")]
    pub repository: String,
    #[serde(deserialize_with = "de_u64")]
    pub number: u64,
    #[serde(deserialize_with = "de_string_2")]
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadCreateImportedNativeThread {
    pub r#ref: OrchestrationV2CommandThreadCreateImportedNativeThreadRef,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<OrchestrationV2ProviderThreadNativeMetadata>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadCreateImportedNativeThreadRef {
    pub driver: ProviderDriverKind,
    #[serde(deserialize_with = "de_string_2")]
    pub native_id: String,
    pub strength: lit::Strong,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ProviderThreadNativeMetadata {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_selection: Option<ModelSelection>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_string"
    )]
    pub title: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_string"
    )]
    pub updated_at: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_identity_version: Option<lit::N2>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub fork_head_message_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claude_attachment_budget:
        Option<OrchestrationV2ProviderThreadNativeMetadataClaudeAttachmentBudget>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claude_delivered_app_context: Option<IndexMap<String, String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ProviderThreadNativeMetadataClaudeAttachmentBudget {
    #[serde(deserialize_with = "de_u64_2")]
    pub bytes_used: u64,
    #[serde(deserialize_with = "de_u64_2")]
    pub pages_used: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadCreateInitialMessage {
    pub message_id: MessageId,
    pub text: String,
    pub attachments: Vec<ChatAttachment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<OrchestrationMessageContext>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub title_seed: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduled_task_id: Option<ScheduledTaskId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender_thread_id: Option<ThreadId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_sender: Option<OrchestrationV2LinkedSender>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_schema: Option<IndexMap<String, Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_strategy: Option<OrchestrationV2ThreadLaunchWorkspaceStrategy>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2LinkedSender {
    pub environment_id: EnvironmentId,
    pub thread_id: ThreadId,
    pub title: String,
}

tagged_union! {
pub enum OrchestrationV2ThreadLaunchWorkspaceStrategy: "type" {
Root(OrchestrationV2ThreadLaunchWorkspaceStrategyRoot) = Some("root"),
ExistingWorktree(OrchestrationV2ThreadLaunchWorkspaceStrategyExistingWorktree) = Some("existing_worktree"),
Worktree(OrchestrationV2ThreadLaunchWorkspaceStrategyWorktree) = Some("worktree"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadLaunchWorkspaceStrategyRoot {
    pub r#type: lit::Root,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2_2"
    )]
    pub branch: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadLaunchWorkspaceStrategyExistingWorktree {
    pub r#type: lit::ExistingWorktree,
    #[serde(deserialize_with = "de_string_2")]
    pub worktree_path: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2_2"
    )]
    pub branch: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadLaunchWorkspaceStrategyWorktree {
    pub r#type: lit::Worktree,
    #[serde(deserialize_with = "de_string_9")]
    pub base_ref: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2_2"
    )]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_from_origin: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_orchestration_v2_thread_launc"
    )]
    pub repositories:
        Option<Vec<OrchestrationV2ThreadLaunchWorkspaceStrategyWorktreeRepositoriesItem>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discovered_optional: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadLaunchWorkspaceStrategyWorktreeRepositoriesItem {
    #[serde(deserialize_with = "de_string_2")]
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadArchive {
    pub r#type: lit::ThreadArchive,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadUnarchive {
    pub r#type: lit::ThreadUnarchive,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadDelete {
    pub r#type: lit::ThreadDelete,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub only_if_unused: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadSettle {
    pub r#type: lit::ThreadSettle,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_latest_run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settled_at: Option<DateTimeUtc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadAutoSettle {
    pub r#type: lit::ThreadAutoSettle,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    pub snapshot_at: DateTimeUtc,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settled_at: Option<DateTimeUtc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadUnsettle {
    pub r#type: lit::ThreadUnsettle,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    pub reason: lit::User,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub restore_unsettled_at: Option<Option<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadSnooze {
    pub r#type: lit::ThreadSnooze,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    pub snoozed_until: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadUnsnooze {
    pub r#type: lit::ThreadUnsnooze,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    pub reason: lit::User,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadAutoSettleSet {
    pub r#type: lit::ThreadAutoSettleSet,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadPin {
    pub r#type: lit::ThreadPin,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub order_key: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadUnpin {
    pub r#type: lit::ThreadUnpin,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadTagSet {
    pub r#type: lit::ThreadTagSet,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de_string_10")]
    pub tag: String,
    pub tagged: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadGroupSet {
    pub r#type: lit::ThreadGroupSet,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub group: Option<ThreadGroup>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub expected_group: Option<Option<ThreadGroup>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadToolOverridesSet {
    pub r#type: lit::ThreadToolOverridesSet,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    pub tool_overrides: ThreadToolOverrides,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadPinReorder {
    pub r#type: lit::ThreadPinReorder,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de_string_2")]
    pub order_key: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadActiveReorder {
    pub r#type: lit::ThreadActiveReorder,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de_string_2")]
    pub order_key: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadVisit {
    pub r#type: lit::ThreadVisit,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    pub visited_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opened: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5_2"
    )]
    pub search_query: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadMarkUnread {
    pub r#type: lit::ThreadMarkUnread,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadMetadataUpdate {
    pub r#type: lit::ThreadMetadataUpdate,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub regenerate_title: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_string_2"
    )]
    pub branch: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_string"
    )]
    pub worktree_path: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_string"
    )]
    pub expected_worktree_path: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_string_2"
    )]
    pub expected_branch: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation: Option<OrchestrationV2CommandThreadMetadataUpdateContinuation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_empty: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub limit_recovery: Option<Option<OrchestrationV2LimitRecoveryUpdate>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub linked_pull_request: Option<Option<ThreadLinkedPullRequest>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum OrchestrationV2CommandThreadMetadataUpdateContinuation {
    Text(OrchestrationV2CommandThreadMetadataUpdateContinuationText),
    ResumeRunId(OrchestrationV2CommandThreadMetadataUpdateContinuationResumeRunId),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadMetadataUpdateContinuationText {
    pub message_id: MessageId,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadMetadataUpdateContinuationResumeRunId {
    pub message_id: MessageId,
    pub resume_run_id: RunId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self")]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2LimitRecoveryUpdate {
    pub run_id: RunId,
    pub reset_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_resume: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snooze: Option<bool>,
}
checked!(
    OrchestrationV2LimitRecoveryUpdate,
    check_orchestration_v2_limit_recovery_update
);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadPullRequestLink {
    pub r#type: lit::ThreadPullRequestLink,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de_string_2")]
    pub host: String,
    #[serde(deserialize_with = "de_string_2")]
    pub repository: String,
    #[serde(deserialize_with = "de_u64")]
    pub number: u64,
    #[serde(deserialize_with = "de_string_2")]
    pub url: String,
    pub source: ThreadPullRequestLinkSource,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub repository_web_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadPullRequestUnlink {
    pub r#type: lit::ThreadPullRequestUnlink,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de_string_2")]
    pub host: String,
    #[serde(deserialize_with = "de_string_2")]
    pub repository: String,
    #[serde(deserialize_with = "de_u64")]
    pub number: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadPullRequestLinkSync {
    pub r#type: lit::ThreadPullRequestLinkSync,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de_string_2")]
    pub host: String,
    #[serde(deserialize_with = "de_string_2")]
    pub repository: String,
    #[serde(deserialize_with = "de_u64")]
    pub number: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub url: Option<String>,
    pub snapshot: ThreadPullRequestSnapshot,
    #[serde(deserialize_with = "de::required")]
    pub stack: Option<ThreadPullRequestStack>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadIssueLink {
    pub r#type: lit::ThreadIssueLink,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    pub tracker: IssueTrackerKind,
    #[serde(deserialize_with = "de_string_2")]
    pub host: String,
    #[serde(deserialize_with = "de_string_2")]
    pub scope: String,
    #[serde(deserialize_with = "de_string_2")]
    pub key: String,
    pub project_id: ProjectId,
    #[serde(deserialize_with = "de_string_2")]
    pub url: String,
    #[serde(deserialize_with = "de_string_2")]
    pub display_key: String,
    #[serde(deserialize_with = "de_string_2")]
    pub title: String,
    pub source: ThreadIssueLinkSource,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadIssueUnlink {
    pub r#type: lit::ThreadIssueUnlink,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    pub tracker: IssueTrackerKind,
    #[serde(deserialize_with = "de_string_2")]
    pub host: String,
    #[serde(deserialize_with = "de_string_2")]
    pub scope: String,
    #[serde(deserialize_with = "de_string_2")]
    pub key: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadPullRequestWatch {
    pub r#type: lit::ThreadPullRequestWatch,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de_string_2")]
    pub host: String,
    #[serde(deserialize_with = "de_string_2")]
    pub repository: String,
    #[serde(deserialize_with = "de_u64")]
    pub number: u64,
    pub watching: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<PullRequestWatchUntil>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks_pending: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub expected_ended_watch: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<OrchestrationV2CommandThreadPullRequestWatchLink>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadPullRequestWatchLink {
    #[serde(deserialize_with = "de_string_2")]
    pub url: String,
    pub source: ThreadPullRequestLinkSource,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub repository_web_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadPullRequestSync {
    pub r#type: lit::ThreadPullRequestSync,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    pub project_id: ProjectId,
    #[serde(deserialize_with = "de_u64_2")]
    pub snapshot_sequence: u64,
    pub expected: OrchestrationV2CommandThreadPullRequestSyncExpected,
    #[serde(deserialize_with = "de::required")]
    pub branch_pull_request: Option<ThreadLinkedPullRequest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_pull_request: Option<ThreadLinkedPullRequest>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadPullRequestSyncExpected {
    #[serde(deserialize_with = "de_string_2")]
    pub workspace_root: String,
    #[serde(deserialize_with = "de_option_string_2")]
    pub branch: Option<String>,
    #[serde(deserialize_with = "de_option_string")]
    pub worktree_path: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub linked_pull_request: Option<ThreadLinkedPullRequest>,
    #[serde(deserialize_with = "de::required")]
    pub branch_pull_request: Option<ThreadLinkedPullRequest>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadTitleRegenerationComplete {
    pub r#type: lit::ThreadTitleRegenerationComplete,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    pub request_id: CommandId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<ThreadTitleRegenerationOutcome>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadRuntimeModeSet {
    pub r#type: lit::ThreadRuntimeModeSet,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    pub runtime_mode: RuntimeMode,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadInteractionModeSet {
    pub r#type: lit::ThreadInteractionModeSet,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    pub interaction_mode: ProviderInteractionMode,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadModelSelectionSet {
    pub r#type: lit::ThreadModelSelectionSet,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    pub model_selection: ModelSelection,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandProviderSessionDetach {
    pub r#type: lit::ProviderSessionDetach,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    pub provider_session_id: ProviderSessionId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandMessageDispatch {
    pub r#type: lit::MessageDispatch,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notification: Option<OrchestrationV2Notification>,
    pub created_by: OrchestrationV2Actor,
    pub creation_source: OrchestrationV2CreationSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduled_task_id: Option<ScheduledTaskId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender_thread_id: Option<ThreadId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_sender: Option<OrchestrationV2LinkedSender>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_compaction: Option<OrchestrationV2IdleCompaction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fresh_context: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_schema: Option<IndexMap<String, Value>>,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    pub message_id: MessageId,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<OrchestrationMessageContext>,
    pub attachments: Vec<ChatAttachment>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub title_seed: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_selection: Option<ModelSelection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_plan_ref: Option<OrchestrationV2CommandMessageDispatchSourcePlanRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restart_continuation_of_run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage_limit_continuation_of_run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manual_continuation_of_run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steer_follow_up_of_run_id: Option<RunId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub steer_follow_up_after_run_ordinal: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage_limit_recovery_request_id: Option<CommandId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery_intent: Option<OrchestrationV2CommandMessageDispatchDeliveryIntent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub explicit_queue: Option<lit::True>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegated_completion: Option<OrchestrationV2CommandMessageDispatchDelegatedCompletion>,
    pub dispatch_mode: OrchestrationV2CommandMessageDispatchDispatchMode,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2Notification {
    pub source: OrchestrationV2NotificationSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_run_id: Option<RunId>,
    pub outcome: MonitorNotificationSourcePullRequestSectionOutcome,
    #[serde(deserialize_with = "de_string_2")]
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threads: Option<Vec<OrchestrationV2ThreadReference>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandMessageDispatchSourcePlanRef {
    pub thread_id: ThreadId,
    pub plan_id: PlanId,
}

string_enum! {
pub enum OrchestrationV2CommandMessageDispatchDeliveryIntent {
Auto = "auto",
Steer = "steer",
Restart = "restart",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandMessageDispatchDelegatedCompletion {
    pub parent_run_id: RunId,
    #[serde(deserialize_with = "de_u64")]
    pub generation: u64,
    pub task_ids: Vec<NodeId>,
}

tagged_union! {
pub enum OrchestrationV2CommandMessageDispatchDispatchMode: "type" {
DeferStart(OrchestrationV2CommandMessageDispatchDispatchModeDeferStart) = Some("defer_start"),
SteerActive(OrchestrationV2CommandMessageDispatchDispatchModeSteerActive) = Some("steer_active"),
RestartActive(OrchestrationV2CommandMessageDispatchDispatchModeRestartActive) = Some("restart_active"),
QueueAfterActive(OrchestrationV2CommandMessageDispatchDispatchModeQueueAfterActive) = Some("queue_after_active"),
StartImmediately(OrchestrationV2CommandMessageDispatchDispatchModeStartImmediately) = Some("start_immediately"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandMessageDispatchDispatchModeDeferStart {
    pub r#type: lit::DeferStart,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_strategy: Option<OrchestrationV2ThreadLaunchWorkspaceStrategy>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandMessageDispatchDispatchModeSteerActive {
    pub r#type: lit::SteerActive,
    pub target_run_id: RunId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandMessageDispatchDispatchModeRestartActive {
    pub r#type: lit::RestartActive,
    pub target_run_id: RunId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandMessageDispatchDispatchModeQueueAfterActive {
    pub r#type: lit::QueueAfterActive,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandMessageDispatchDispatchModeStartImmediately {
    pub r#type: lit::StartImmediately,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandPreparedRunRelease {
    pub r#type: lit::PreparedRunRelease,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    pub run_id: RunId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandNotificationDeliveryAccept {
    pub r#type: lit::NotificationDeliveryAccept,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    pub message_id: MessageId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandPreparedRunProgress {
    pub r#type: lit::PreparedRunProgress,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    pub run_id: RunId,
    pub phase: OrchestrationV2CommandPreparedRunProgressPhase,
}

string_enum! {
pub enum OrchestrationV2CommandPreparedRunProgressPhase {
Worktree = "worktree",
Setup = "setup",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandPreparedRunFail {
    pub r#type: lit::PreparedRunFail,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    pub run_id: RunId,
    pub failure: OrchestrationV2ProviderFailure,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ProviderFailure {
    pub class: OrchestrationV2ProviderFailureClass,
    #[serde(deserialize_with = "de_string_11")]
    pub message: String,
    #[serde(deserialize_with = "de_option_string_6_2")]
    pub code: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub retryable: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub reset_at: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_7"
    )]
    pub verification_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandPreparedRunRetry {
    pub r#type: lit::PreparedRunRetry,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    pub run_id: RunId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandSubagentStop {
    pub r#type: lit::SubagentStop,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    pub run_id: RunId,
    pub subagent_id: NodeId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandRunInterrupt {
    pub r#type: lit::RunInterrupt,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    pub run_id: RunId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped_by: Option<OrchestrationV2ThreadReference>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold_queue: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandQueuedMessagePromoteToSteer {
    pub r#type: lit::QueuedMessagePromoteToSteer,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    pub queued_run_id: RunId,
    pub target_run_id: RunId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unattended: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandQueueResume {
    pub r#type: lit::QueueResume,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandQueuedRunStart {
    pub r#type: lit::QueuedRunStart,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    pub run_id: RunId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandQueuedRunReorder {
    pub r#type: lit::QueuedRunReorder,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    pub run_id: RunId,
    #[serde(deserialize_with = "de::required")]
    pub before_run_id: Option<RunId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandQueuedRunCancel {
    pub r#type: lit::QueuedRunCancel,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    pub run_id: RunId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandQueuedRunEdit {
    pub r#type: lit::QueuedRunEdit,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_selection: Option<ModelSelection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<OrchestrationMessageContext>,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    pub run_id: RunId,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachments: Option<Vec<ChatAttachment>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandRuntimeRequestRespond {
    pub r#type: lit::RuntimeRequestRespond,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    pub request_id: RuntimeRequestId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<ProviderApprovalDecision>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feedback: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answers: Option<IndexMap<String, Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_selection: Option<ModelSelection>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_index_map_string_vec_user_input_a"
    )]
    pub attachments_by_question_id: Option<
        IndexMap<String, Vec<UserInputAttachmentAnswerPayloadAttachmentsByQuestionIdValueItem>>,
    >,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_by: Option<OrchestrationV2Actor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub creation_source: Option<OrchestrationV2CreationSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answered_by: Option<OrchestrationV2ThreadReference>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadUserInputDismiss {
    pub r#type: lit::ThreadUserInputDismiss,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    pub request_id: RuntimeRequestId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandCheckpointRollback {
    pub r#type: lit::CheckpointRollback,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restore_files: Option<bool>,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    pub scope_id: CheckpointScopeId,
    pub checkpoint_id: CheckpointId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadFork {
    pub r#type: lit::ThreadFork,
    pub created_by: OrchestrationV2Actor,
    pub creation_source: OrchestrationV2CreationSource,
    pub command_id: CommandId,
    pub source_thread_id: ThreadId,
    pub target_thread_id: ThreadId,
    pub source_point: OrchestrationV2ThreadForkSourcePoint,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side_chat: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<DateTimeUtc>,
}

tagged_union! {
pub enum OrchestrationV2ThreadForkSourcePoint: "type" {
LatestStable(OrchestrationV2ThreadForkSourcePointLatestStable) = Some("latest_stable"),
Run(OrchestrationV2ThreadForkSourcePointRun) = Some("run"),
Checkpoint(OrchestrationV2ThreadForkSourcePointCheckpoint) = Some("checkpoint"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadForkSourcePointLatestStable {
    pub r#type: lit::LatestStable,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadForkSourcePointRun {
    pub r#type: lit::Run,
    pub run_id: RunId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadForkSourcePointCheckpoint {
    pub r#type: lit::Checkpoint,
    pub checkpoint_id: CheckpointId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadMergeBack {
    pub r#type: lit::ThreadMergeBack,
    pub created_by: OrchestrationV2Actor,
    pub creation_source: OrchestrationV2CreationSource,
    pub command_id: CommandId,
    pub source_thread_id: ThreadId,
    pub target_thread_id: ThreadId,
    pub source_point: OrchestrationV2ThreadForkSourcePoint,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<DateTimeUtc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandDelegatedTaskRequest {
    pub r#type: lit::DelegatedTaskRequest,
    pub created_by: OrchestrationV2Actor,
    pub creation_source: OrchestrationV2CreationSource,
    pub command_id: CommandId,
    pub parent_thread_id: ThreadId,
    pub parent_run_id: RunId,
    pub parent_node_id: NodeId,
    #[serde(deserialize_with = "de_string_2")]
    pub task: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub title: Option<String>,
    pub model_selection: ModelSelection,
    pub runtime_mode: RuntimeMode,
    pub interaction_mode: ProviderInteractionMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_strategy: Option<OrchestrationV2ThreadLaunchWorkspaceStrategy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completion_wake: Option<OrchestrationV2CommandDelegatedTaskRequestCompletionWake>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<DateTimeUtc>,
}

string_enum! {
pub enum OrchestrationV2CommandDelegatedTaskRequestCompletionWake {
Always = "always",
SettledOnly = "settled_only",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandDelegatedTaskWakePolicy {
    pub r#type: lit::DelegatedTaskWakePolicy,
    pub command_id: CommandId,
    pub parent_thread_id: ThreadId,
    pub task_id: NodeId,
    pub completion_wake: OrchestrationV2CommandDelegatedTaskRequestCompletionWake,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandDelegatedTaskCompletionDeliveryAcknowledge {
    pub r#type: lit::DelegatedTaskCompletionDeliveryAcknowledge,
    pub command_id: CommandId,
    pub parent_thread_id: ThreadId,
    pub task_id: NodeId,
    #[serde(deserialize_with = "de::required")]
    pub observed_by_run_id: Option<RunId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandDelegatedTaskCompletionDeliveryDispose {
    pub r#type: lit::DelegatedTaskCompletionDeliveryDispose,
    pub command_id: CommandId,
    pub parent_thread_id: ThreadId,
    pub task_id: NodeId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandThreadCreatedRecord {
    pub r#type: lit::ThreadCreatedRecord,
    pub command_id: CommandId,
    pub parent_thread_id: ThreadId,
    pub parent_run_id: RunId,
    pub parent_node_id: NodeId,
    pub target_thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub target_run_id: Option<RunId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandProviderSwitch {
    pub r#type: lit::ProviderSwitch,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    pub model_selection: ModelSelection,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandOutputError {
    #[serde(rename = "_tag")]
    pub tag: lit::OrchestrationV2CommandOutputError,
    pub thread_id: ThreadId,
    pub message: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub cause: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2CommandOutputFrame {
    pub kind: OrchestrationV2CommandOutputFrameKind,
    pub text: String,
    pub truncated: bool,
    pub running: bool,
}

string_enum! {
pub enum OrchestrationV2CommandOutputFrameKind {
Replace = "replace",
Append = "append",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ContextCapabilities {
    pub accepts_system_context: bool,
    pub accepts_developer_context: bool,
    pub accepts_synthetic_user_context: bool,
    pub can_generate_summaries: bool,
    pub can_consume_handoff_summaries: bool,
    pub supports_delta_handoff: bool,
    pub supports_full_thread_handoff: bool,
    #[serde(deserialize_with = "de_option_u64_3")]
    pub max_recommended_handoff_chars: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ContextHandoff {
    pub id: ContextHandoffId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub transfer_id: Option<Option<ContextTransferId>>,
    pub thread_id: ThreadId,
    pub target_run_id: RunId,
    pub from_provider_thread_ids: Vec<ProviderThreadId>,
    pub to_provider_thread_id: ProviderThreadId,
    pub covered_run_ordinals: OrchestrationV2ContextHandoffCoveredRunOrdinals,
    pub strategy: OrchestrationV2ContextHandoffStrategy,
    pub status: OrchestrationV2ContextHandoffStatus,
    #[serde(deserialize_with = "de::required")]
    pub summary_message_id: Option<MessageId>,
    pub summary_text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history: Option<OrchestrationV2ContextHandoffHistory>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery: Option<OrchestrationV2ContextHandoffDelivery>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_omitted: Option<lit::True>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail_in_turn_item: Option<lit::True>,
    #[serde(deserialize_with = "de::required")]
    pub created_by_provider_instance_id: Option<ProviderInstanceId>,
    pub created_at: DateTimeUtc,
    pub updated_at: DateTimeUtc,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ContextHandoffCoveredRunOrdinals {
    #[serde(deserialize_with = "de_u64")]
    pub from: u64,
    #[serde(deserialize_with = "de_u64")]
    pub to: u64,
}

string_enum! {
pub enum OrchestrationV2ContextHandoffStrategy {
DeltaSinceTargetLastSeen = "delta_since_target_last_seen",
ForkDeltaSummary = "fork_delta_summary",
FullThreadSummary = "full_thread_summary",
CheckpointSummary = "checkpoint_summary",
ManualContext = "manual_context",
}
}

string_enum! {
pub enum OrchestrationV2ContextHandoffStatus {
Pending = "pending",
Ready = "ready",
Failed = "failed",
Superseded = "superseded",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ContextHandoffHistory {
    pub messages: Vec<OrchestrationV2HistoricalMessage>,
    pub coverage: String,
    #[serde(deserialize_with = "de_u64_2")]
    pub omitted_items: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub omitted_item_ids: Option<Vec<TurnItemId>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub omitted_runs: Option<Vec<OrchestrationV2ContextHandoffHistoryOmittedRunsItem>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2HistoricalMessage {
    pub role: OrchestrationThreadSearchSource,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage_limit_resume: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compaction_command: Option<bool>,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    pub item_id: TurnItemId,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    pub status: String,
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ContextHandoffHistoryOmittedRunsItem {
    pub run_id: RunId,
    #[serde(serialize_with = "json::numbers")]
    pub through_ordinal: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ContextHandoffDelivery {
    pub native_thread_id: String,
    pub status: OrchestrationV2ContextHandoffDeliveryStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    pub item_ids: Vec<TurnItemId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub omitted_item_ids: Option<Vec<TurnItemId>>,
}

string_enum! {
pub enum OrchestrationV2ContextHandoffDeliveryStatus {
Pending = "pending",
Injected = "injected",
Inline = "inline",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ContextHandoffJson {
    pub id: ContextHandoffId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub transfer_id: Option<Option<ContextTransferId>>,
    pub thread_id: ThreadId,
    pub target_run_id: RunId,
    pub from_provider_thread_ids: Vec<ProviderThreadId>,
    pub to_provider_thread_id: ProviderThreadId,
    pub covered_run_ordinals: OrchestrationV2ContextHandoffCoveredRunOrdinals,
    pub strategy: OrchestrationV2ContextHandoffStrategy,
    pub status: OrchestrationV2ContextHandoffStatus,
    #[serde(deserialize_with = "de::required")]
    pub summary_message_id: Option<MessageId>,
    pub summary_text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history: Option<OrchestrationV2ContextHandoffHistory>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery: Option<OrchestrationV2ContextHandoffDelivery>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_omitted: Option<lit::True>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail_in_turn_item: Option<lit::True>,
    #[serde(deserialize_with = "de::required")]
    pub created_by_provider_instance_id: Option<ProviderInstanceId>,
    pub created_at: DateTimeUtc,
    pub updated_at: DateTimeUtc,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ContextSourcePoint {
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkpoint_id: Option<CheckpointId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_item_id: Option<TurnItemId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_thread_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_turn_ref: Option<OrchestrationV2ProviderRef>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ProviderRef {
    pub driver: ProviderDriverKind,
    #[serde(deserialize_with = "de_option_string")]
    pub native_id: Option<String>,
    pub strength: OrchestrationV2NativeRefStrength,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub fingerprint: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub ordinal: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ContextTransfer {
    pub id: ContextTransferId,
    pub r#type: OrchestrationV2ContextTransferType,
    pub source_thread_id: ThreadId,
    pub target_thread_id: ThreadId,
    pub source_point: OrchestrationV2ContextSourcePoint,
    #[serde(deserialize_with = "de::required")]
    pub base_point: Option<OrchestrationV2ContextSourcePoint>,
    #[serde(deserialize_with = "de::required")]
    pub source_provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_token_usage: Option<OrchestrationV2ProviderTurnTokenUsage>,
    #[serde(deserialize_with = "de::required")]
    pub target_provider_instance_id: Option<ProviderInstanceId>,
    #[serde(deserialize_with = "de::required")]
    pub target_run_id: Option<RunId>,
    pub status: OrchestrationV2ContextTransferStatus,
    #[serde(deserialize_with = "de::required")]
    pub resolution: Option<OrchestrationV2ContextTransferResolution>,
    pub created_by: OrchestrationV2Actor,
    #[serde(deserialize_with = "de::required")]
    pub error: Option<String>,
    pub created_at: DateTimeUtc,
    pub updated_at: DateTimeUtc,
    #[serde(deserialize_with = "de::required")]
    pub consumed_at: Option<DateTimeUtc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ProviderTurnTokenUsage {
    #[serde(deserialize_with = "de_u64_2")]
    pub used_tokens: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_u64"
    )]
    pub max_tokens: Option<Option<u64>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub input_tokens: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub cached_input_tokens: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub output_tokens: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub reasoning_output_tokens: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub prompt_cache_ttl_ms: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub auto_compact_threshold: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_cache_expires_at: Option<String>,
    pub updated_at: String,
}

string_enum! {
pub enum OrchestrationV2ContextTransferStatus {
Pending = "pending",
ResolvedNative = "resolved_native",
ResolvedPortable = "resolved_portable",
Failed = "failed",
Consumed = "consumed",
Superseded = "superseded",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum OrchestrationV2ContextTransferResolution {
    ProviderThreadRef(OrchestrationV2ContextTransferResolutionProviderThreadRef),
    Member1(OrchestrationV2ContextTransferResolutionMember1),
    Member2(OrchestrationV2ContextTransferResolutionMember2),
    Member3(OrchestrationV2ContextTransferResolutionMember3),
    Member4(OrchestrationV2ContextTransferResolutionMember4),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ContextTransferResolutionProviderThreadRef {
    pub strategy: lit::NativeFork,
    pub provider_thread_ref: OrchestrationV2ProviderRef,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ContextTransferResolutionMember1 {
    pub strategy: lit::PortableContext,
    pub context_handoff_id: ContextHandoffId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ContextTransferResolutionMember2 {
    pub strategy: lit::DeltaContext,
    pub context_handoff_id: ContextHandoffId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ContextTransferResolutionMember3 {
    pub strategy: lit::ForkDeltaContext,
    pub context_handoff_id: ContextHandoffId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ContextTransferResolutionMember4 {
    pub strategy: lit::CheckpointContext,
    pub context_handoff_id: ContextHandoffId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ContextTransferJson {
    pub id: ContextTransferId,
    pub r#type: OrchestrationV2ContextTransferType,
    pub source_thread_id: ThreadId,
    pub target_thread_id: ThreadId,
    pub source_point: OrchestrationV2ContextSourcePoint,
    #[serde(deserialize_with = "de::required")]
    pub base_point: Option<OrchestrationV2ContextSourcePoint>,
    #[serde(deserialize_with = "de::required")]
    pub source_provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_token_usage: Option<OrchestrationV2ProviderTurnTokenUsage>,
    #[serde(deserialize_with = "de::required")]
    pub target_provider_instance_id: Option<ProviderInstanceId>,
    #[serde(deserialize_with = "de::required")]
    pub target_run_id: Option<RunId>,
    pub status: OrchestrationV2ContextTransferStatus,
    #[serde(deserialize_with = "de::required")]
    pub resolution: Option<OrchestrationV2ContextTransferResolution>,
    pub created_by: OrchestrationV2Actor,
    #[serde(deserialize_with = "de::required")]
    pub error: Option<String>,
    pub created_at: DateTimeUtc,
    pub updated_at: DateTimeUtc,
    #[serde(deserialize_with = "de::required")]
    pub consumed_at: Option<DateTimeUtc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ConversationMessage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notification: Option<OrchestrationV2Notification>,
    pub created_by: OrchestrationV2Actor,
    pub creation_source: OrchestrationV2CreationSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduled_task_id: Option<ScheduledTaskId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follows_thread_selection: Option<lit::True>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender_thread_id: Option<ThreadId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_sender: Option<OrchestrationV2LinkedSender>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_compaction: Option<OrchestrationV2IdleCompaction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow_script: Option<bool>,
    pub id: MessageId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    pub role: OrchestrationV2LatestVisibleMessageSummaryRole,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<OrchestrationMessageContext>,
    pub attachments: Vec<ChatAttachment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_sizes: Option<IndexMap<String, AssetImageDimensions>>,
    pub streaming: bool,
    pub created_at: DateTimeUtc,
    pub updated_at: DateTimeUtc,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegated_completion: Option<OrchestrationV2ConversationMessageDelegatedCompletion>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ConversationMessageDelegatedCompletion {
    pub parent_run_id: RunId,
    #[serde(deserialize_with = "de_u64")]
    pub generation: u64,
    pub task_ids: Vec<NodeId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ConversationMessageJson {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notification: Option<OrchestrationV2Notification>,
    pub created_by: OrchestrationV2Actor,
    pub creation_source: OrchestrationV2CreationSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduled_task_id: Option<ScheduledTaskId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follows_thread_selection: Option<lit::True>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender_thread_id: Option<ThreadId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_sender: Option<OrchestrationV2LinkedSender>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_compaction: Option<OrchestrationV2IdleCompaction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow_script: Option<bool>,
    pub id: MessageId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    pub role: OrchestrationV2LatestVisibleMessageSummaryRole,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<OrchestrationMessageContext>,
    pub attachments: Vec<ChatAttachment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_sizes: Option<IndexMap<String, AssetImageDimensions>>,
    pub streaming: bool,
    pub created_at: DateTimeUtc,
    pub updated_at: DateTimeUtc,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegated_completion: Option<OrchestrationV2ConversationMessageDelegatedCompletion>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DelegatedCompletionCohort {
    pub disposition: OrchestrationV2DelegatedCompletionCohortDisposition,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub reopened_after_stop: Option<lit::True>,
    #[serde(deserialize_with = "de_u64")]
    pub next_generation: u64,
    #[serde(deserialize_with = "de::required")]
    pub delivery: Option<OrchestrationV2DelegatedCompletionDelivery>,
}

string_enum! {
pub enum OrchestrationV2DelegatedCompletionCohortDisposition {
Open = "open",
Stopped = "stopped",
Disposed = "disposed",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DelegatedCompletionDelivery {
    #[serde(deserialize_with = "de_u64")]
    pub generation: u64,
    pub message_id: MessageId,
    pub task_ids: Vec<NodeId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DelegatedCompletionTaskDelivery {
    pub state: OrchestrationV2DelegatedCompletionTaskDeliveryState,
    #[serde(deserialize_with = "de::required")]
    pub observed_by_run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared_remote_result: Option<lit::True>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DispatchCommandError {
    #[serde(rename = "_tag")]
    pub tag: lit::OrchestrationV2DispatchCommandError,
    pub command_id: CommandId,
    pub command_type: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub cause: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DispatchCommandResult {
    #[serde(deserialize_with = "de_u64_2")]
    pub sequence: u64,
}

tagged_union! {
pub enum OrchestrationV2DomainEvent: "type" {
ThreadCreated(Box<OrchestrationV2DomainEventThreadCreated>) = Some("thread.created"),
ThreadArchived(Box<OrchestrationV2DomainEventThreadArchived>) = Some("thread.archived") | Some("thread.unarchived") | Some("thread.deleted") | Some("thread.settled") | Some("thread.unsettled") | Some("thread.snoozed") | Some("thread.unsnoozed") | Some("thread.pinned") | Some("thread.auto-settle-set") | Some("thread.unpinned") | Some("thread.pin-reordered") | Some("thread.active-reordered") | Some("thread.tags-updated") | Some("thread.tool-overrides-updated") | Some("thread.visited") | Some("thread.marked-unread") | Some("thread.metadata-updated") | Some("thread.pull-request-synced") | Some("thread.issue-synced") | Some("thread.runtime-mode-updated") | Some("thread.interaction-mode-updated") | Some("thread.model-selection-updated") | Some("thread.provider-switched"),
ThreadPullRequestLinkUpdated(Box<OrchestrationV2DomainEventThreadPullRequestLinkUpdated>) = Some("thread.pull-request-link-updated"),
ThreadVisitRecorded(Box<OrchestrationV2DomainEventThreadVisitRecorded>) = Some("thread.visit-recorded"),
RunCreated(Box<OrchestrationV2DomainEventRunCreated>) = Some("run.created"),
RunUpdated(Box<OrchestrationV2DomainEventRunUpdated>) = Some("run.updated"),
RunBackgroundWorkCancelled(Box<OrchestrationV2DomainEventRunBackgroundWorkCancelled>) = Some("run.background-work-cancelled"),
RunOutputSubmitted(Box<OrchestrationV2DomainEventRunOutputSubmitted>) = Some("run.output-submitted"),
RunAttemptCreated(Box<OrchestrationV2DomainEventRunAttemptCreated>) = Some("run-attempt.created"),
RunAttemptUpdated(Box<OrchestrationV2DomainEventRunAttemptUpdated>) = Some("run-attempt.updated"),
NodeUpdated(Box<OrchestrationV2DomainEventNodeUpdated>) = Some("node.updated"),
SubagentUpdated(Box<OrchestrationV2DomainEventSubagentUpdated>) = Some("subagent.updated"),
ProviderSessionAttached(Box<OrchestrationV2DomainEventProviderSessionAttached>) = Some("provider-session.attached") | Some("provider-session.updated"),
ProviderSessionDetached(Box<OrchestrationV2DomainEventProviderSessionDetached>) = Some("provider-session.detached"),
ProviderThreadUpdated(Box<OrchestrationV2DomainEventProviderThreadUpdated>) = Some("provider-thread.updated"),
ProviderTurnUpdated(Box<OrchestrationV2DomainEventProviderTurnUpdated>) = Some("provider-turn.updated"),
RuntimeRequestUpdated(Box<OrchestrationV2DomainEventRuntimeRequestUpdated>) = Some("runtime-request.updated"),
MessageUpdated(Box<OrchestrationV2DomainEventMessageUpdated>) = Some("message.updated"),
TurnItemUpdated(Box<OrchestrationV2DomainEventTurnItemUpdated>) = Some("turn-item.updated"),
PlanUpdated(Box<OrchestrationV2DomainEventPlanUpdated>) = Some("plan.updated"),
CheckpointScopeCreated(Box<OrchestrationV2DomainEventCheckpointScopeCreated>) = Some("checkpoint-scope.created"),
CheckpointCaptured(Box<OrchestrationV2DomainEventCheckpointCaptured>) = Some("checkpoint.captured"),
CheckpointRollbackRequested(Box<OrchestrationV2DomainEventCheckpointRollbackRequested>) = Some("checkpoint.rollback-requested"),
ContextHandoffUpdated(Box<OrchestrationV2DomainEventContextHandoffUpdated>) = Some("context-handoff.updated"),
ContextTransferCreated(Box<OrchestrationV2DomainEventContextTransferCreated>) = Some("context-transfer.created"),
ContextTransferUpdated(Box<OrchestrationV2DomainEventContextTransferUpdated>) = Some("context-transfer.updated"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventThreadCreated {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::ThreadCreated,
    pub payload: OrchestrationV2AppThread,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventThreadArchived {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: OrchestrationV2DomainEventThreadArchivedType,
    pub payload: OrchestrationV2AppThread,
}

string_enum! {
pub enum OrchestrationV2DomainEventThreadArchivedType {
ThreadArchived = "thread.archived",
ThreadUnarchived = "thread.unarchived",
ThreadDeleted = "thread.deleted",
ThreadSettled = "thread.settled",
ThreadUnsettled = "thread.unsettled",
ThreadSnoozed = "thread.snoozed",
ThreadUnsnoozed = "thread.unsnoozed",
ThreadPinned = "thread.pinned",
ThreadAutoSettleSet = "thread.auto-settle-set",
ThreadUnpinned = "thread.unpinned",
ThreadPinReordered = "thread.pin-reordered",
ThreadActiveReordered = "thread.active-reordered",
ThreadTagsUpdated = "thread.tags-updated",
ThreadToolOverridesUpdated = "thread.tool-overrides-updated",
ThreadVisited = "thread.visited",
ThreadMarkedUnread = "thread.marked-unread",
ThreadMetadataUpdated = "thread.metadata-updated",
ThreadPullRequestSynced = "thread.pull-request-synced",
ThreadIssueSynced = "thread.issue-synced",
ThreadRuntimeModeUpdated = "thread.runtime-mode-updated",
ThreadInteractionModeUpdated = "thread.interaction-mode-updated",
ThreadModelSelectionUpdated = "thread.model-selection-updated",
ThreadProviderSwitched = "thread.provider-switched",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventThreadPullRequestLinkUpdated {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::ThreadPullRequestLinkUpdated,
    pub payload: ThreadPullRequestLink,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventThreadVisitRecorded {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::ThreadVisitRecorded,
    pub payload: OrchestrationV2ThreadVisit,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadVisit {
    #[serde(default)]
    pub last_visited_at: Option<DateTimeUtc>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_lenient_option_option_orchestration_v2_thread_op"
    )]
    pub opens: Option<Option<OrchestrationV2ThreadOpens>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventRunCreated {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::RunCreated,
    pub payload: OrchestrationV2Run,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2Run {
    pub id: RunId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de_u64")]
    pub ordinal: u64,
    pub provider_instance_id: ProviderInstanceId,
    pub model_selection: ModelSelection,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    pub user_message_id: MessageId,
    #[serde(deserialize_with = "de::required")]
    pub root_node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub active_attempt_id: Option<RunAttemptId>,
    pub status: OrchestrationV2RunStatus,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_u64_2"
    )]
    pub queue_position: Option<Option<u64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue_held: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub explicit_queue: Option<lit::True>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steer_when_ready_run_id: Option<RunId>,
    pub requested_at: DateTimeUtc,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub checkpoint_id: Option<CheckpointId>,
    #[serde(deserialize_with = "de::required")]
    pub context_handoff_id: Option<ContextHandoffId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restart_continuation_of_run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manual_continuation_of_run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage_limit_continuation_of_run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegated_task_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_started_at: Option<DateTimeUtc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restart_cancelled_background_work:
        Option<Vec<OrchestrationV2RestartCancelledBackgroundWork>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_plan_ref: Option<OrchestrationV2RunSourcePlanRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegated_completion: Option<OrchestrationV2DelegatedCompletionCohort>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_preparation: Option<OrchestrationV2ThreadLaunchWorkspaceStrategy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fresh_context: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_schema: Option<IndexMap<String, Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<OrchestrationV2RunOutput>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2RestartCancelledBackgroundWork {
    pub kind: OrchestrationV2RestartCancelledBackgroundWorkKind,
    #[serde(deserialize_with = "de_string_2")]
    pub label: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub awaited: Option<lit::True>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
}

string_enum! {
pub enum OrchestrationV2RestartCancelledBackgroundWorkKind {
Subagent = "subagent",
Shell = "shell",
Monitor = "monitor",
Task = "task",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2RunSourcePlanRef {
    pub thread_id: ThreadId,
    pub plan_id: PlanId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2RunOutput {
    pub value: Value,
    pub submitted_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventRunUpdated {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::RunUpdated,
    pub payload: OrchestrationV2Run,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventRunBackgroundWorkCancelled {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::RunBackgroundWorkCancelled,
    pub payload: OrchestrationV2RunBackgroundWorkCancelled,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2RunBackgroundWorkCancelled {
    pub run_id: RunId,
    pub restart_cancelled_background_work: Vec<OrchestrationV2RestartCancelledBackgroundWork>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventRunOutputSubmitted {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::RunOutputSubmitted,
    pub payload: OrchestrationV2RunOutputSubmitted,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2RunOutputSubmitted {
    pub run_id: RunId,
    pub output: OrchestrationV2RunOutput,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventRunAttemptCreated {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::RunAttemptCreated,
    pub payload: OrchestrationV2RunAttempt,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2RunAttempt {
    pub id: RunAttemptId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_thread_id: Option<String>,
    pub run_id: RunId,
    #[serde(deserialize_with = "de_u64")]
    pub attempt_ordinal: u64,
    pub root_node_id: NodeId,
    pub provider_instance_id: ProviderInstanceId,
    pub provider_thread_id: ProviderThreadId,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    pub reason: OrchestrationV2RunAttemptReason,
    pub status: OrchestrationV2RunAttemptStatus,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_modes: Option<OrchestrationV2RunAttemptStartedModes>,
}

string_enum! {
pub enum OrchestrationV2RunAttemptReason {
Initial = "initial",
SteeringRestart = "steering_restart",
Retry = "retry",
ProviderRecovery = "provider_recovery",
}
}

string_enum! {
pub enum OrchestrationV2RunAttemptStatus {
Pending = "pending",
Running = "running",
Completed = "completed",
Interrupted = "interrupted",
Failed = "failed",
Cancelled = "cancelled",
Superseded = "superseded",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2RunAttemptStartedModes {
    pub runtime_mode: RuntimeMode,
    pub interaction_mode: ProviderInteractionMode,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventRunAttemptUpdated {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::RunAttemptUpdated,
    pub payload: OrchestrationV2RunAttempt,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventNodeUpdated {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::NodeUpdated,
    pub payload: OrchestrationV2ExecutionNode,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ExecutionNode {
    pub id: NodeId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub parent_node_id: Option<NodeId>,
    pub root_node_id: NodeId,
    pub kind: OrchestrationV2ExecutionNodeKind,
    pub status: OrchestrationV2ExecutionNodeStatus,
    pub counts_for_run: bool,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub runtime_request_id: Option<RuntimeRequestId>,
    #[serde(deserialize_with = "de::required")]
    pub checkpoint_scope_id: Option<CheckpointScopeId>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
}

string_enum! {
pub enum OrchestrationV2ExecutionNodeKind {
RootTurn = "root_turn",
AssistantMessage = "assistant_message",
Reasoning = "reasoning",
Plan = "plan",
TodoList = "todo_list",
ToolCall = "tool_call",
ApprovalRequest = "approval_request",
UserInputRequest = "user_input_request",
Subagent = "subagent",
Hook = "hook",
System = "system",
}
}

string_enum! {
pub enum OrchestrationV2ExecutionNodeStatus {
Idle = "idle",
Pending = "pending",
Running = "running",
Waiting = "waiting",
Completed = "completed",
Interrupted = "interrupted",
Failed = "failed",
Cancelled = "cancelled",
RolledBack = "rolled_back",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventSubagentUpdated {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::SubagentUpdated,
    pub payload: OrchestrationV2Subagent,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2Subagent {
    pub id: NodeId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    pub parent_node_id: NodeId,
    pub origin: OrchestrationV2SubagentOrigin,
    pub created_by: OrchestrationV2Actor,
    pub driver: ProviderDriverKind,
    pub provider_instance_id: ProviderInstanceId,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub child_thread_id: Option<ThreadId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_child: Option<OrchestrationV2RemoteTaskChild>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_result_run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub native_task_ref: Option<OrchestrationV2ProviderRef>,
    pub prompt: String,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_selection: Option<ModelSelection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub executed_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completion_wake: Option<OrchestrationV2CommandDelegatedTaskRequestCompletionWake>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completion_delivery: Option<OrchestrationV2DelegatedCompletionTaskDelivery>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cancelled_run_id: Option<RunId>,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parked: Option<lit::True>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow: Option<OrchestrationV2SubagentWorkflow>,
    #[serde(deserialize_with = "de::required")]
    pub result: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub prompt_omitted: Option<lit::True>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub result_omitted: Option<lit::True>,
}

string_enum! {
pub enum OrchestrationV2SubagentOrigin {
ProviderNative = "provider_native",
AppOwned = "app_owned",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2RemoteTaskChild {
    pub environment_id: EnvironmentId,
    pub thread_id: ThreadId,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped_there: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub stop_count: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2SubagentWorkflow {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_handles: Option<OrchestrationV2WorkflowRunHandles>,
    pub phases: Vec<OrchestrationV2WorkflowPhase>,
    pub agents: Vec<OrchestrationV2WorkflowAgent>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub total_tokens: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub tool_calls: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub duration_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2WorkflowRunHandles {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub run_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub transcript_dir: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub script_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2WorkflowPhase {
    #[serde(deserialize_with = "de_u64_2")]
    pub index: u64,
    #[serde(deserialize_with = "de_string_2")]
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2WorkflowAgent {
    #[serde(deserialize_with = "de_u64_2")]
    pub index: u64,
    #[serde(deserialize_with = "de_string_2")]
    pub label: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub agent_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub child_thread_id: Option<ThreadId>,
    pub state: OrchestrationV2WorkflowAgentState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub phase_index: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub phase_title: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub model: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub effort: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub speed: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub attempt: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub total_tokens: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub tool_calls: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub duration_ms: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub queued_at: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub started_at: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub completed_at: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_8"
    )]
    pub prompt: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_8"
    )]
    pub result: Option<String>,
}

string_enum! {
pub enum OrchestrationV2WorkflowAgentState {
Queued = "queued",
Running = "running",
Completed = "completed",
Failed = "failed",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventProviderSessionAttached {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: OrchestrationV2DomainEventProviderSessionAttachedType,
    pub payload: OrchestrationV2ProviderSession,
}

string_enum! {
pub enum OrchestrationV2DomainEventProviderSessionAttachedType {
ProviderSessionAttached = "provider-session.attached",
ProviderSessionUpdated = "provider-session.updated",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ProviderSession {
    pub id: ProviderSessionId,
    pub driver: ProviderDriverKind,
    pub provider_instance_id: ProviderInstanceId,
    pub status: OrchestrationV2ProviderSessionStatus,
    #[serde(deserialize_with = "de_string_2")]
    pub cwd: String,
    #[serde(deserialize_with = "de_option_string")]
    pub model: Option<String>,
    pub capabilities: OrchestrationV2ProviderCapabilities,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_9"
    )]
    pub startup_phase: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub startup_phase_thread_id: Option<ThreadId>,
    pub created_at: DateTimeUtc,
    pub updated_at: DateTimeUtc,
    #[serde(deserialize_with = "de::required")]
    pub last_error: Option<String>,
}

string_enum! {
pub enum OrchestrationV2ProviderSessionStatus {
Starting = "starting",
Ready = "ready",
Running = "running",
Waiting = "waiting",
Stopped = "stopped",
Error = "error",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ProviderCapabilities {
    pub sessions: OrchestrationV2SessionCapabilities,
    pub threads: OrchestrationV2ThreadCapabilities,
    pub turns: OrchestrationV2TurnCapabilities,
    pub streaming: OrchestrationV2StreamingCapabilities,
    pub tools: OrchestrationV2ToolCapabilities,
    pub approvals: OrchestrationV2ApprovalCapabilities,
    pub planning: OrchestrationV2PlanningCapabilities,
    pub subagents: OrchestrationV2SubagentCapabilities,
    pub context: OrchestrationV2ContextCapabilities,
    pub checkpointing: OrchestrationV2CheckpointCapabilities,
    pub identity: OrchestrationV2IdentityCapabilities,
    #[serde(
        default = "default_orchestration_v2_provider_capabilities_runtime_policy",
        deserialize_with = "de_null_default_orchestration_v2_runtime_policy_capabili"
    )]
    pub runtime_policy: OrchestrationV2RuntimePolicyCapabilities,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2SessionCapabilities {
    pub supports_multiple_provider_threads_per_session: bool,
    pub supports_model_switch_in_session: bool,
    pub supports_provider_switching_via_handoff: bool,
    pub supports_runtime_mode_switch_in_session: bool,
    pub pending_requests_survive_restart: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadCapabilities {
    pub can_create_empty_thread: bool,
    pub can_read_thread_snapshot: bool,
    pub can_rollback_thread: bool,
    pub can_fork_thread: bool,
    pub can_fork_from_turn: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub can_fork_while_source_running: Option<bool>,
    pub can_fork_from_subagent_thread: bool,
    pub exposes_native_thread_id: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnCapabilities {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_native_goals: Option<bool>,
    pub exposes_native_turn_id: bool,
    pub emits_turn_started: bool,
    pub emits_turn_completed: bool,
    pub supports_interrupt: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_native_resume: Option<bool>,
    pub supports_active_steering: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_steering_interrupts_tools: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_steering_accepts_attachments: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_steering_during_compaction: Option<bool>,
    pub supports_steering_by_interrupt_restart: bool,
    pub supports_queued_messages: bool,
    pub terminal_status_quality: OrchestrationV2NativeRefStrength,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2StreamingCapabilities {
    pub streams_assistant_text: bool,
    pub streams_reasoning: bool,
    pub streams_tool_output: bool,
    pub streams_plan_text: bool,
    pub emits_message_completed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ToolCapabilities {
    pub exposes_tool_item_ids: bool,
    pub emits_tool_started: bool,
    pub emits_tool_completed: bool,
    pub emits_tool_output: bool,
    pub supports_mcp_tools: bool,
    pub supports_dynamic_tool_callbacks: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_background_wait: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2PlanningCapabilities {
    pub emits_plan_updated: bool,
    pub emits_todo_list: bool,
    pub emits_proposed_plan: bool,
    pub supports_structured_questions: bool,
    pub plan_deltas_have_item_ids: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2SubagentCapabilities {
    pub supports_subagents: bool,
    pub exposes_subagent_thread_ids: bool,
    pub emits_subagent_lifecycle: bool,
    pub can_wait_for_subagents: bool,
    pub can_close_subagents: bool,
    pub can_fork_subagent_thread: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2IdentityCapabilities {
    pub native_thread_ids: OrchestrationV2NativeRefStrength,
    pub native_turn_ids: OrchestrationV2NativeRefStrength,
    pub native_item_ids: OrchestrationV2NativeRefStrength,
    pub native_request_ids: OrchestrationV2NativeRefStrength,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2RuntimePolicyCapabilities {
    pub enforcement: OrchestrationV2RuntimePolicyCapabilitiesEnforcement,
}

string_enum! {
pub enum OrchestrationV2RuntimePolicyCapabilitiesEnforcement {
Native = "native",
ClientBoundary = "client-boundary",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventProviderSessionDetached {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::ProviderSessionDetached,
    pub payload: OrchestrationV2ProviderSessionDetached,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ProviderSessionDetached {
    pub provider_session_id: ProviderSessionId,
    pub detached_at: DateTimeUtc,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventProviderThreadUpdated {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::ProviderThreadUpdated,
    pub payload: OrchestrationV2ProviderThread,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ProviderThread {
    pub id: ProviderThreadId,
    pub driver: ProviderDriverKind,
    pub provider_instance_id: ProviderInstanceId,
    #[serde(deserialize_with = "de::required")]
    pub provider_session_id: Option<ProviderSessionId>,
    #[serde(deserialize_with = "de::required")]
    pub app_thread_id: Option<ThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub owner_node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub native_thread_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub native_conversation_head_ref: Option<OrchestrationV2ProviderRef>,
    pub status: OrchestrationV2ProviderThreadStatus,
    #[serde(deserialize_with = "de_option_u64_3")]
    pub first_run_ordinal: Option<u64>,
    #[serde(deserialize_with = "de_option_u64_3")]
    pub last_run_ordinal: Option<u64>,
    pub handoff_ids: Vec<ContextHandoffId>,
    #[serde(deserialize_with = "de::required")]
    pub forked_from: Option<OrchestrationV2ProviderThreadForkedFrom>,
    #[serde(
        default,
        deserialize_with = "de_null_default_vec_orchestration_v2_pending_background_"
    )]
    pub pending_background_tasks: Vec<OrchestrationV2PendingBackgroundTask>,
    #[serde(default)]
    pub context_usage: Option<ThreadTokenUsageSnapshot>,
    #[serde(default)]
    pub native_metadata: Option<OrchestrationV2ProviderThreadNativeMetadata>,
    #[serde(default)]
    pub goal: Option<OrchestrationV2ProviderGoal>,
    pub created_at: DateTimeUtc,
    pub updated_at: DateTimeUtc,
}

string_enum! {
pub enum OrchestrationV2ProviderThreadStatus {
NotLoaded = "not_loaded",
Idle = "idle",
Active = "active",
Archived = "archived",
Closed = "closed",
Error = "error",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ProviderThreadForkedFrom {
    pub provider_thread_id: ProviderThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkpoint_id: Option<CheckpointId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventProviderTurnUpdated {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::ProviderTurnUpdated,
    pub payload: OrchestrationV2ProviderTurn,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ProviderTurn {
    pub id: ProviderTurnId,
    pub provider_thread_id: ProviderThreadId,
    pub node_id: NodeId,
    #[serde(deserialize_with = "de::required")]
    pub run_attempt_id: Option<RunAttemptId>,
    #[serde(deserialize_with = "de::required")]
    pub native_turn_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_thread_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de_u64")]
    pub ordinal: u64,
    pub status: OrchestrationV2ProviderTurnStatus,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_usage: Option<OrchestrationV2ProviderTurnTokenUsage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_token_usage: Option<TurnTokenUsage>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_dropped: Option<lit::True>,
}

string_enum! {
pub enum OrchestrationV2ProviderTurnStatus {
Pending = "pending",
Running = "running",
Completed = "completed",
Interrupted = "interrupted",
Failed = "failed",
Cancelled = "cancelled",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventRuntimeRequestUpdated {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::RuntimeRequestUpdated,
    pub payload: OrchestrationV2RuntimeRequest,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2RuntimeRequest {
    pub id: RuntimeRequestId,
    pub node_id: NodeId,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_request_ref: Option<OrchestrationV2ProviderRef>,
    pub kind: OrchestrationV2PendingRuntimeRequestSummaryKind,
    pub status: OrchestrationV2RuntimeRequestStatus,
    pub response_capability: OrchestrationV2RuntimeRequestResponseCapability,
    pub created_at: DateTimeUtc,
    #[serde(deserialize_with = "de::required")]
    pub resolved_at: Option<DateTimeUtc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<ProviderApprovalDecision>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feedback: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answers: Option<IndexMap<String, Value>>,
}

string_enum! {
pub enum OrchestrationV2RuntimeRequestStatus {
Pending = "pending",
Resolved = "resolved",
Expired = "expired",
Cancelled = "cancelled",
}
}

tagged_union! {
pub enum OrchestrationV2RuntimeRequestResponseCapability: "type" {
Live(OrchestrationV2RuntimeRequestResponseCapabilityLive) = Some("live"),
Message(OrchestrationV2RuntimeRequestResponseCapabilityMessage) = Some("message"),
NotResumable(OrchestrationV2RuntimeRequestResponseCapabilityNotResumable) = Some("not_resumable"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2RuntimeRequestResponseCapabilityLive {
    pub r#type: lit::Live,
    pub provider_session_id: ProviderSessionId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_feedback: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2RuntimeRequestResponseCapabilityMessage {
    pub r#type: lit::Message,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2RuntimeRequestResponseCapabilityNotResumable {
    pub r#type: lit::NotResumable,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventMessageUpdated {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::MessageUpdated,
    pub payload: OrchestrationV2ConversationMessage,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventTurnItemUpdated {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::TurnItemUpdated,
    pub payload: OrchestrationV2TurnItem,
}

tagged_union! {
pub enum OrchestrationV2TurnItem: "type" {
Notification(Box<OrchestrationV2TurnItemNotification>) = Some("notification"),
UserMessage(Box<OrchestrationV2TurnItemUserMessage>) = Some("user_message"),
AssistantMessage(Box<OrchestrationV2TurnItemAssistantMessage>) = Some("assistant_message"),
Reasoning(Box<OrchestrationV2TurnItemReasoning>) = Some("reasoning"),
ProposedPlan(Box<OrchestrationV2TurnItemProposedPlan>) = Some("proposed_plan"),
TodoList(Box<OrchestrationV2TurnItemTodoList>) = Some("todo_list"),
UserInputRequest(Box<OrchestrationV2TurnItemUserInputRequest>) = Some("user_input_request"),
FileChange(Box<OrchestrationV2TurnItemFileChange>) = Some("file_change"),
CommandExecution(Box<OrchestrationV2TurnItemCommandExecution>) = Some("command_execution"),
FileSearch(Box<OrchestrationV2TurnItemFileSearch>) = Some("file_search"),
WebSearch(Box<OrchestrationV2TurnItemWebSearch>) = Some("web_search"),
ApprovalRequest(Box<OrchestrationV2TurnItemApprovalRequest>) = Some("approval_request"),
Checkpoint(Box<OrchestrationV2TurnItemCheckpoint>) = Some("checkpoint"),
RunInterruptRequest(Box<OrchestrationV2TurnItemRunInterruptRequest>) = Some("run_interrupt_request"),
RunInterruptResult(Box<OrchestrationV2TurnItemRunInterruptResult>) = Some("run_interrupt_result"),
SystemNotice(Box<OrchestrationV2TurnItemSystemNotice>) = Some("system_notice"),
Error(Box<OrchestrationV2TurnItemError>) = Some("error"),
Compaction(Box<OrchestrationV2TurnItemCompaction>) = Some("compaction"),
Handoff(Box<OrchestrationV2TurnItemHandoff>) = Some("handoff"),
Fork(Box<OrchestrationV2TurnItemFork>) = Some("fork"),
ThreadCreated(Box<OrchestrationV2TurnItemThreadCreated>) = Some("thread_created"),
SecretRequest(Box<OrchestrationV2TurnItemSecretRequest>) = Some("secret_request"),
LinkRequest(Box<OrchestrationV2TurnItemLinkRequest>) = Some("link_request"),
HandoffRequest(Box<OrchestrationV2TurnItemHandoffRequest>) = Some("handoff_request"),
Subagent(Box<OrchestrationV2TurnItemSubagent>) = Some("subagent"),
DynamicTool(Box<OrchestrationV2TurnItemDynamicTool>) = Some("dynamic_tool"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemNotification {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::Notification,
    pub source: OrchestrationV2NotificationSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_run_id: Option<RunId>,
    pub outcome: MonitorNotificationSourcePullRequestSectionOutcome,
    #[serde(deserialize_with = "de_string_2")]
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threads: Option<Vec<OrchestrationV2ThreadReference>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail_truncated: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemNotificationDeferredWork {
    #[serde(deserialize_with = "de_string_2")]
    pub cursor: String,
    #[serde(deserialize_with = "de_u64")]
    pub item_count: u64,
    #[serde(deserialize_with = "de_u64_2")]
    pub last_ordinal: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_turn: Option<lit::True>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemUserMessage {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub created_by: OrchestrationV2Actor,
    pub creation_source: OrchestrationV2CreationSource,
    pub r#type: lit::UserMessage,
    pub message_id: MessageId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduled_task_id: Option<ScheduledTaskId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender_thread_id: Option<ThreadId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_sender: Option<OrchestrationV2LinkedSender>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_compaction: Option<OrchestrationV2IdleCompaction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow_script: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fresh_context: Option<bool>,
    pub input_intent: OrchestrationV2UserMessageInputIntent,
    pub text: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub text_omitted: Option<lit::True>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<OrchestrationMessageContext>,
    pub attachments: Vec<ChatAttachment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_switch: Option<OrchestrationV2ModelSwitch>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ModelSwitch {
    pub from: ModelSelection,
    pub to: ModelSelection,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemAssistantMessage {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::AssistantMessage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<OrchestrationV2TurnItemAssistantMessagePhase>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery: Option<lit::Async>,
    pub message_id: MessageId,
    pub text: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub text_omitted: Option<lit::True>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachments: Option<Vec<ChatAttachment>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_sizes: Option<IndexMap<String, AssetImageDimensions>>,
    pub streaming: bool,
}

string_enum! {
pub enum OrchestrationV2TurnItemAssistantMessagePhase {
Commentary = "commentary",
PartialAnswer = "partial_answer",
FinalAnswer = "final_answer",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemReasoning {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::Reasoning,
    pub text: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub text_omitted: Option<lit::True>,
    pub streaming: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemProposedPlan {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::ProposedPlan,
    pub plan_id: PlanId,
    pub markdown: String,
    pub streaming: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemTodoList {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::TodoList,
    pub plan_id: PlanId,
    pub steps: Vec<OrchestrationV2PlanStep>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub explanation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2PlanStep {
    #[serde(deserialize_with = "de_string_2")]
    pub id: String,
    #[serde(deserialize_with = "de_string_2")]
    pub text: String,
    pub status: OrchestrationV2PlanStepStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_anchor_at: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub duration_ms: Option<u64>,
}

string_enum! {
pub enum OrchestrationV2PlanStepStatus {
Pending = "pending",
Running = "running",
Completed = "completed",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemUserInputRequest {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::UserInputRequest,
    pub request_id: RuntimeRequestId,
    pub questions: Vec<OrchestrationV2UserInputQuestion>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question_answer: Option<UserInputAttachmentAnswerPayload>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answered_by: Option<OrchestrationV2ThreadReference>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_mode: Option<lit::Message>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2UserInputQuestion {
    #[serde(deserialize_with = "de_string_2")]
    pub id: String,
    #[serde(deserialize_with = "de_string_2")]
    pub header: String,
    #[serde(deserialize_with = "de_string_2")]
    pub question: String,
    pub options: Vec<OrchestrationV2UserInputQuestionOptionsItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub multi_select: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub min_selections: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_custom_answer: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_answer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2UserInputQuestionOptionsItem {
    #[serde(deserialize_with = "de_string_2")]
    pub label: String,
    #[serde(deserialize_with = "de_string_2")]
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemFileChange {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::FileChange,
    #[serde(deserialize_with = "de_string_2")]
    pub file_name: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub additions: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub deletions: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_str: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_str: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_str: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<OrchestrationV2FileOperation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changes: Option<Vec<OrchestrationV2FileChangeDetail>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2FileChangeDetail {
    #[serde(deserialize_with = "de_string_2")]
    pub operation: String,
    #[serde(deserialize_with = "de_string_2")]
    pub path: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub old_path: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub file_type: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub mime_type: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemCommandExecution {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::CommandExecution,
    pub input: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_omitted: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_indicates_failure: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_i64"
    )]
    pub exit_code: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monitor: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completion_wake: Option<lit::Always>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemFileSearch {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::FileSearch,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub results: Option<Vec<OrchestrationV2FileSearchResult>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2FileSearchResult {
    #[serde(deserialize_with = "de_string_7")]
    pub file_name: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub line: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub column: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemWebSearch {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::WebSearch,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub patterns: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub results: Option<Vec<OrchestrationV2WebSearchResult>>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2WebSearchResult {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snippet: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemApprovalRequest {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::ApprovalRequest,
    pub request_id: RuntimeRequestId,
    pub request_kind: ProviderRequestKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_access_override: Option<ProviderApprovalFullAccessOverride>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub push_hooks: Option<ProviderApprovalPushHooks>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<Vec<ProviderApprovalOption>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemCheckpoint {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::Checkpoint,
    pub checkpoint_id: CheckpointId,
    pub scope_id: CheckpointScopeId,
    pub files: Vec<OrchestrationV2CheckpointFileSummary>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub files_total: Option<OrchestrationV2CheckpointFileTotals>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub files_omitted: Option<lit::True>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemRunInterruptRequest {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::RunInterruptRequest,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped_by: Option<OrchestrationV2ThreadReference>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub unresponsive_at: Option<DateTimeUtc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemRunInterruptResult {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::RunInterruptResult,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemSystemNotice {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::SystemNotice,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<OrchestrationV2TurnItemSystemNoticeLevel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp_sign_in: Option<OrchestrationV2TurnItemSystemNoticeMcpSignIn>,
}

string_enum! {
pub enum OrchestrationV2TurnItemSystemNoticeLevel {
Info = "info",
Warning = "warning",
Error = "error",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemSystemNoticeMcpSignIn {
    pub server: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub requested: Option<lit::True>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemError {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::Error,
    pub failure: OrchestrationV2ProviderFailure,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry: Option<OrchestrationV2ProviderRetry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ProviderRetry {
    #[serde(deserialize_with = "de_u64")]
    pub attempt: u64,
    #[serde(deserialize_with = "de_option_u64_3")]
    pub max_attempts: Option<u64>,
    #[serde(deserialize_with = "de_option_u64_2_2")]
    pub retry_delay_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemCompaction {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::Compaction,
    #[serde(deserialize_with = "de::required")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub before_token_count: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub after_token_count: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemHandoff {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::Handoff,
    pub context_handoff_id: ContextHandoffId,
    pub from_provider_thread_ids: Vec<ProviderThreadId>,
    pub to_provider_thread_id: ProviderThreadId,
    pub from_provider_instance_ids: Vec<ProviderInstanceId>,
    pub to_provider_instance_id: ProviderInstanceId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_model_selections: Option<Vec<ModelSelection>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_model: Option<String>,
    pub strategy: OrchestrationV2ContextHandoffStrategy,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemFork {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::Fork,
    pub source: OrchestrationV2TurnItemForkSource,
    pub target_thread_id: ThreadId,
}

tagged_union! {
pub enum OrchestrationV2TurnItemForkSource: "type" {
Run(OrchestrationV2TurnItemForkSourceRun) = Some("run"),
Node(OrchestrationV2TurnItemForkSourceNode) = Some("node"),
ProviderThread(OrchestrationV2TurnItemForkSourceProviderThread) = Some("provider_thread"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemForkSourceRun {
    pub r#type: lit::Run,
    pub thread_id: ThreadId,
    pub run_id: RunId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemForkSourceNode {
    pub r#type: lit::Node,
    pub node_id: NodeId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemForkSourceProviderThread {
    pub r#type: lit::ProviderThread,
    pub provider_thread_id: ProviderThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_turn_id: Option<ProviderTurnId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemThreadCreated {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::ThreadCreated2,
    pub target_thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub target_run_id: Option<RunId>,
    pub target_provider_instance_id: ProviderInstanceId,
    #[serde(deserialize_with = "de_string_2")]
    pub target_model: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemSecretRequest {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::SecretRequest,
    #[serde(deserialize_with = "de_string_2")]
    pub label: String,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery: Option<lit::File>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fields: Option<Vec<OrchestrationV2SecretRequestField>>,
    pub secret_status: OrchestrationV2SecretRequestStatus,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2SecretRequestField {
    #[serde(deserialize_with = "de_string_2")]
    pub name: String,
    #[serde(deserialize_with = "de_string_2")]
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub optional: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemLinkRequest {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::LinkRequest,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub url: Option<String>,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment_id: Option<EnvironmentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_access: Option<AuthMcpClientAccess>,
    pub link_status: OrchestrationV2LinkRequestStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_environment_id: Option<EnvironmentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_access: Option<AuthMcpClientAccess>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemHandoffRequest {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::HandoffRequest,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment_id: Option<EnvironmentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<ProjectId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation_prompt: Option<String>,
    pub handoff_status: OrchestrationV2HandoffRequestStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepted_environment_id: Option<EnvironmentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepted_label: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub accepted_handoff_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemSubagent {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::Subagent,
    pub subagent_id: NodeId,
    pub origin: OrchestrationV2SubagentOrigin,
    pub driver: ProviderDriverKind,
    pub provider_instance_id: ProviderInstanceId,
    #[serde(deserialize_with = "de::required")]
    pub child_thread_id: Option<ThreadId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_child: Option<OrchestrationV2RemoteTaskChild>,
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub result: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub prompt_omitted: Option<lit::True>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub result_omitted: Option<lit::True>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemDynamicTool {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::DynamicTool,
    #[serde(deserialize_with = "de_option_string")]
    pub tool_name: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub viewed_image_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewed_image_dimensions: Option<AssetImageDimensions>,
    pub input: Value,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub output: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_omitted: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_expired: Option<lit::True>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventPlanUpdated {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::PlanUpdated,
    pub payload: OrchestrationV2PlanArtifact,
}

tagged_union! {
pub enum OrchestrationV2PlanArtifact: "kind" {
ProposedPlan(OrchestrationV2PlanArtifactProposedPlan) = Some("proposed_plan"),
TodoList(OrchestrationV2PlanArtifactTodoList) = Some("todo_list"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2PlanArtifactProposedPlan {
    pub id: PlanId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    pub node_id: NodeId,
    pub status: OrchestrationV2PlanArtifactProposedPlanStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail_in_turn_item: Option<lit::True>,
    pub kind: lit::ProposedPlan,
    pub markdown: String,
}

string_enum! {
pub enum OrchestrationV2PlanArtifactProposedPlanStatus {
Draft = "draft",
Active = "active",
Completed = "completed",
Superseded = "superseded",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2PlanArtifactTodoList {
    pub id: PlanId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    pub node_id: NodeId,
    pub status: OrchestrationV2PlanArtifactProposedPlanStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail_in_turn_item: Option<lit::True>,
    pub kind: lit::TodoList,
    pub steps: Vec<OrchestrationV2PlanStep>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub explanation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reported_by_run_id: Option<RunId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventCheckpointScopeCreated {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::CheckpointScopeCreated,
    pub payload: OrchestrationV2CheckpointScope,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventCheckpointCaptured {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::CheckpointCaptured,
    pub payload: OrchestrationV2Checkpoint,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventCheckpointRollbackRequested {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::CheckpointRollbackRequested,
    pub payload: OrchestrationV2CheckpointRollbackRequest,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventContextHandoffUpdated {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::ContextHandoffUpdated,
    pub payload: OrchestrationV2ContextHandoff,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventContextTransferCreated {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::ContextTransferCreated,
    pub payload: OrchestrationV2ContextTransfer,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventContextTransferUpdated {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::ContextTransferUpdated,
    pub payload: OrchestrationV2ContextTransfer,
}

tagged_union! {
pub enum OrchestrationV2DomainEventJson: "type" {
ThreadCreated(Box<OrchestrationV2DomainEventJsonThreadCreated>) = Some("thread.created"),
ThreadArchived(Box<OrchestrationV2DomainEventJsonThreadArchived>) = Some("thread.archived") | Some("thread.unarchived") | Some("thread.deleted") | Some("thread.settled") | Some("thread.unsettled") | Some("thread.snoozed") | Some("thread.unsnoozed") | Some("thread.pinned") | Some("thread.auto-settle-set") | Some("thread.unpinned") | Some("thread.pin-reordered") | Some("thread.active-reordered") | Some("thread.tags-updated") | Some("thread.tool-overrides-updated") | Some("thread.visited") | Some("thread.marked-unread") | Some("thread.pull-request-synced") | Some("thread.issue-synced") | Some("thread.metadata-updated") | Some("thread.runtime-mode-updated") | Some("thread.interaction-mode-updated") | Some("thread.model-selection-updated") | Some("thread.provider-switched"),
ThreadPullRequestLinkUpdated(Box<OrchestrationV2DomainEventJsonThreadPullRequestLinkUpdated>) = Some("thread.pull-request-link-updated"),
ThreadVisitRecorded(Box<OrchestrationV2DomainEventJsonThreadVisitRecorded>) = Some("thread.visit-recorded"),
RunCreated(Box<OrchestrationV2DomainEventJsonRunCreated>) = Some("run.created"),
RunUpdated(Box<OrchestrationV2DomainEventJsonRunUpdated>) = Some("run.updated"),
RunBackgroundWorkCancelled(Box<OrchestrationV2DomainEventJsonRunBackgroundWorkCancelled>) = Some("run.background-work-cancelled"),
RunOutputSubmitted(Box<OrchestrationV2DomainEventJsonRunOutputSubmitted>) = Some("run.output-submitted"),
RunAttemptCreated(Box<OrchestrationV2DomainEventJsonRunAttemptCreated>) = Some("run-attempt.created"),
RunAttemptUpdated(Box<OrchestrationV2DomainEventJsonRunAttemptUpdated>) = Some("run-attempt.updated"),
NodeUpdated(Box<OrchestrationV2DomainEventJsonNodeUpdated>) = Some("node.updated"),
SubagentUpdated(Box<OrchestrationV2DomainEventJsonSubagentUpdated>) = Some("subagent.updated"),
ProviderSessionAttached(Box<OrchestrationV2DomainEventJsonProviderSessionAttached>) = Some("provider-session.attached") | Some("provider-session.updated"),
ProviderSessionDetached(Box<OrchestrationV2DomainEventJsonProviderSessionDetached>) = Some("provider-session.detached"),
ProviderThreadUpdated(Box<OrchestrationV2DomainEventJsonProviderThreadUpdated>) = Some("provider-thread.updated"),
ProviderTurnUpdated(Box<OrchestrationV2DomainEventJsonProviderTurnUpdated>) = Some("provider-turn.updated"),
RuntimeRequestUpdated(Box<OrchestrationV2DomainEventJsonRuntimeRequestUpdated>) = Some("runtime-request.updated"),
MessageUpdated(Box<OrchestrationV2DomainEventJsonMessageUpdated>) = Some("message.updated"),
TurnItemUpdated(Box<OrchestrationV2DomainEventJsonTurnItemUpdated>) = Some("turn-item.updated"),
PlanUpdated(Box<OrchestrationV2DomainEventJsonPlanUpdated>) = Some("plan.updated"),
CheckpointScopeCreated(Box<OrchestrationV2DomainEventJsonCheckpointScopeCreated>) = Some("checkpoint-scope.created"),
CheckpointCaptured(Box<OrchestrationV2DomainEventJsonCheckpointCaptured>) = Some("checkpoint.captured"),
CheckpointRollbackRequested(Box<OrchestrationV2DomainEventJsonCheckpointRollbackRequested>) = Some("checkpoint.rollback-requested"),
ContextHandoffUpdated(Box<OrchestrationV2DomainEventJsonContextHandoffUpdated>) = Some("context-handoff.updated"),
ContextTransferCreated(Box<OrchestrationV2DomainEventJsonContextTransferCreated>) = Some("context-transfer.created"),
ContextTransferUpdated(Box<OrchestrationV2DomainEventJsonContextTransferUpdated>) = Some("context-transfer.updated"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventJsonThreadCreated {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::ThreadCreated,
    pub payload: OrchestrationV2AppThreadJson,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventJsonThreadArchived {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: OrchestrationV2DomainEventJsonThreadArchivedType,
    pub payload: OrchestrationV2AppThreadJson,
}

string_enum! {
pub enum OrchestrationV2DomainEventJsonThreadArchivedType {
ThreadArchived = "thread.archived",
ThreadUnarchived = "thread.unarchived",
ThreadDeleted = "thread.deleted",
ThreadSettled = "thread.settled",
ThreadUnsettled = "thread.unsettled",
ThreadSnoozed = "thread.snoozed",
ThreadUnsnoozed = "thread.unsnoozed",
ThreadPinned = "thread.pinned",
ThreadAutoSettleSet = "thread.auto-settle-set",
ThreadUnpinned = "thread.unpinned",
ThreadPinReordered = "thread.pin-reordered",
ThreadActiveReordered = "thread.active-reordered",
ThreadTagsUpdated = "thread.tags-updated",
ThreadToolOverridesUpdated = "thread.tool-overrides-updated",
ThreadVisited = "thread.visited",
ThreadMarkedUnread = "thread.marked-unread",
ThreadPullRequestSynced = "thread.pull-request-synced",
ThreadIssueSynced = "thread.issue-synced",
ThreadMetadataUpdated = "thread.metadata-updated",
ThreadRuntimeModeUpdated = "thread.runtime-mode-updated",
ThreadInteractionModeUpdated = "thread.interaction-mode-updated",
ThreadModelSelectionUpdated = "thread.model-selection-updated",
ThreadProviderSwitched = "thread.provider-switched",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventJsonThreadPullRequestLinkUpdated {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::ThreadPullRequestLinkUpdated,
    pub payload: ThreadPullRequestLink,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventJsonThreadVisitRecorded {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::ThreadVisitRecorded,
    pub payload: OrchestrationV2ThreadVisitJson,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadVisitJson {
    #[serde(default)]
    pub last_visited_at: Option<DateTimeUtc>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_lenient_option_option_orchestration_v2_thread_op"
    )]
    pub opens: Option<Option<OrchestrationV2ThreadOpens>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventJsonRunCreated {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::RunCreated,
    pub payload: OrchestrationV2RunJson,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2RunJson {
    pub id: RunId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de_u64")]
    pub ordinal: u64,
    pub provider_instance_id: ProviderInstanceId,
    pub model_selection: ModelSelection,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    pub user_message_id: MessageId,
    #[serde(deserialize_with = "de::required")]
    pub root_node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub active_attempt_id: Option<RunAttemptId>,
    pub status: OrchestrationV2RunStatus,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_u64_2"
    )]
    pub queue_position: Option<Option<u64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue_held: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub explicit_queue: Option<lit::True>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steer_when_ready_run_id: Option<RunId>,
    pub requested_at: DateTimeUtc,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub checkpoint_id: Option<CheckpointId>,
    #[serde(deserialize_with = "de::required")]
    pub context_handoff_id: Option<ContextHandoffId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restart_continuation_of_run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manual_continuation_of_run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage_limit_continuation_of_run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegated_task_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_started_at: Option<DateTimeUtc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restart_cancelled_background_work:
        Option<Vec<OrchestrationV2RestartCancelledBackgroundWork>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_plan_ref: Option<OrchestrationV2RunSourcePlanRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegated_completion: Option<OrchestrationV2DelegatedCompletionCohort>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_preparation: Option<OrchestrationV2ThreadLaunchWorkspaceStrategy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fresh_context: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_schema: Option<IndexMap<String, Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<OrchestrationV2RunOutput>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventJsonRunUpdated {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::RunUpdated,
    pub payload: OrchestrationV2RunJson,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventJsonRunBackgroundWorkCancelled {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::RunBackgroundWorkCancelled,
    pub payload: OrchestrationV2RunBackgroundWorkCancelled,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventJsonRunOutputSubmitted {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::RunOutputSubmitted,
    pub payload: OrchestrationV2RunOutputSubmitted,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventJsonRunAttemptCreated {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::RunAttemptCreated,
    pub payload: OrchestrationV2RunAttemptJson,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2RunAttemptJson {
    pub id: RunAttemptId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_thread_id: Option<String>,
    pub run_id: RunId,
    #[serde(deserialize_with = "de_u64")]
    pub attempt_ordinal: u64,
    pub root_node_id: NodeId,
    pub provider_instance_id: ProviderInstanceId,
    pub provider_thread_id: ProviderThreadId,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    pub reason: OrchestrationV2RunAttemptReason,
    pub status: OrchestrationV2RunAttemptStatus,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_modes: Option<OrchestrationV2RunAttemptStartedModes>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventJsonRunAttemptUpdated {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::RunAttemptUpdated,
    pub payload: OrchestrationV2RunAttemptJson,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventJsonNodeUpdated {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::NodeUpdated,
    pub payload: OrchestrationV2ExecutionNodeJson,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ExecutionNodeJson {
    pub id: NodeId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub parent_node_id: Option<NodeId>,
    pub root_node_id: NodeId,
    pub kind: OrchestrationV2ExecutionNodeKind,
    pub status: OrchestrationV2ExecutionNodeStatus,
    pub counts_for_run: bool,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub runtime_request_id: Option<RuntimeRequestId>,
    #[serde(deserialize_with = "de::required")]
    pub checkpoint_scope_id: Option<CheckpointScopeId>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventJsonSubagentUpdated {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::SubagentUpdated,
    pub payload: OrchestrationV2SubagentJson,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2SubagentJson {
    pub id: NodeId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    pub parent_node_id: NodeId,
    pub origin: OrchestrationV2SubagentOrigin,
    pub created_by: OrchestrationV2Actor,
    pub driver: ProviderDriverKind,
    pub provider_instance_id: ProviderInstanceId,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub child_thread_id: Option<ThreadId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_child: Option<OrchestrationV2RemoteTaskChild>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_result_run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub native_task_ref: Option<OrchestrationV2ProviderRef>,
    pub prompt: String,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_selection: Option<ModelSelection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub executed_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completion_wake: Option<OrchestrationV2CommandDelegatedTaskRequestCompletionWake>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completion_delivery: Option<OrchestrationV2DelegatedCompletionTaskDelivery>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cancelled_run_id: Option<RunId>,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parked: Option<lit::True>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow: Option<OrchestrationV2SubagentWorkflow>,
    #[serde(deserialize_with = "de::required")]
    pub result: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub prompt_omitted: Option<lit::True>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub result_omitted: Option<lit::True>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventJsonProviderSessionAttached {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: OrchestrationV2DomainEventProviderSessionAttachedType,
    pub payload: OrchestrationV2ProviderSessionJson,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ProviderSessionJson {
    pub id: ProviderSessionId,
    pub driver: ProviderDriverKind,
    pub provider_instance_id: ProviderInstanceId,
    pub status: OrchestrationV2ProviderSessionStatus,
    #[serde(deserialize_with = "de_string_2")]
    pub cwd: String,
    #[serde(deserialize_with = "de_option_string")]
    pub model: Option<String>,
    pub capabilities: OrchestrationV2ProviderCapabilities,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_9"
    )]
    pub startup_phase: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub startup_phase_thread_id: Option<ThreadId>,
    pub created_at: DateTimeUtc,
    pub updated_at: DateTimeUtc,
    #[serde(deserialize_with = "de::required")]
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventJsonProviderSessionDetached {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::ProviderSessionDetached,
    pub payload: OrchestrationV2ProviderSessionDetachedJson,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ProviderSessionDetachedJson {
    pub provider_session_id: ProviderSessionId,
    pub detached_at: DateTimeUtc,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventJsonProviderThreadUpdated {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::ProviderThreadUpdated,
    pub payload: OrchestrationV2ProviderThreadJson,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ProviderThreadJson {
    pub id: ProviderThreadId,
    pub driver: ProviderDriverKind,
    pub provider_instance_id: ProviderInstanceId,
    #[serde(deserialize_with = "de::required")]
    pub provider_session_id: Option<ProviderSessionId>,
    #[serde(deserialize_with = "de::required")]
    pub app_thread_id: Option<ThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub owner_node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub native_thread_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub native_conversation_head_ref: Option<OrchestrationV2ProviderRef>,
    pub status: OrchestrationV2ProviderThreadStatus,
    #[serde(deserialize_with = "de_option_u64_3")]
    pub first_run_ordinal: Option<u64>,
    #[serde(deserialize_with = "de_option_u64_3")]
    pub last_run_ordinal: Option<u64>,
    pub handoff_ids: Vec<ContextHandoffId>,
    #[serde(deserialize_with = "de::required")]
    pub forked_from: Option<OrchestrationV2ProviderThreadForkedFrom>,
    #[serde(
        default,
        deserialize_with = "de_null_default_vec_orchestration_v2_pending_background_"
    )]
    pub pending_background_tasks: Vec<OrchestrationV2PendingBackgroundTask>,
    #[serde(default)]
    pub context_usage: Option<ThreadTokenUsageSnapshot>,
    #[serde(default)]
    pub native_metadata: Option<OrchestrationV2ProviderThreadNativeMetadata>,
    #[serde(default)]
    pub goal: Option<OrchestrationV2ProviderGoal>,
    pub created_at: DateTimeUtc,
    pub updated_at: DateTimeUtc,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventJsonProviderTurnUpdated {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::ProviderTurnUpdated,
    pub payload: OrchestrationV2ProviderTurnJson,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ProviderTurnJson {
    pub id: ProviderTurnId,
    pub provider_thread_id: ProviderThreadId,
    pub node_id: NodeId,
    #[serde(deserialize_with = "de::required")]
    pub run_attempt_id: Option<RunAttemptId>,
    #[serde(deserialize_with = "de::required")]
    pub native_turn_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_thread_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de_u64")]
    pub ordinal: u64,
    pub status: OrchestrationV2ProviderTurnStatus,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_usage: Option<OrchestrationV2ProviderTurnTokenUsage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_token_usage: Option<TurnTokenUsage>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_dropped: Option<lit::True>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventJsonRuntimeRequestUpdated {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::RuntimeRequestUpdated,
    pub payload: OrchestrationV2RuntimeRequestJson,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2RuntimeRequestJson {
    pub id: RuntimeRequestId,
    pub node_id: NodeId,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_request_ref: Option<OrchestrationV2ProviderRef>,
    pub kind: OrchestrationV2PendingRuntimeRequestSummaryKind,
    pub status: OrchestrationV2RuntimeRequestStatus,
    pub response_capability: OrchestrationV2RuntimeRequestResponseCapability,
    pub created_at: DateTimeUtc,
    #[serde(deserialize_with = "de::required")]
    pub resolved_at: Option<DateTimeUtc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<ProviderApprovalDecision>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feedback: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answers: Option<IndexMap<String, Value>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventJsonMessageUpdated {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::MessageUpdated,
    pub payload: OrchestrationV2ConversationMessageJson,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventJsonTurnItemUpdated {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::TurnItemUpdated,
    pub payload: OrchestrationV2TurnItemJson,
}

tagged_union! {
pub enum OrchestrationV2TurnItemJson: "type" {
Notification(Box<OrchestrationV2TurnItemJsonNotification>) = Some("notification"),
UserMessage(Box<OrchestrationV2TurnItemJsonUserMessage>) = Some("user_message"),
AssistantMessage(Box<OrchestrationV2TurnItemJsonAssistantMessage>) = Some("assistant_message"),
Reasoning(Box<OrchestrationV2TurnItemJsonReasoning>) = Some("reasoning"),
ProposedPlan(Box<OrchestrationV2TurnItemJsonProposedPlan>) = Some("proposed_plan"),
TodoList(Box<OrchestrationV2TurnItemJsonTodoList>) = Some("todo_list"),
UserInputRequest(Box<OrchestrationV2TurnItemJsonUserInputRequest>) = Some("user_input_request"),
FileChange(Box<OrchestrationV2TurnItemJsonFileChange>) = Some("file_change"),
CommandExecution(Box<OrchestrationV2TurnItemJsonCommandExecution>) = Some("command_execution"),
FileSearch(Box<OrchestrationV2TurnItemJsonFileSearch>) = Some("file_search"),
WebSearch(Box<OrchestrationV2TurnItemJsonWebSearch>) = Some("web_search"),
ApprovalRequest(Box<OrchestrationV2TurnItemJsonApprovalRequest>) = Some("approval_request"),
Checkpoint(Box<OrchestrationV2TurnItemJsonCheckpoint>) = Some("checkpoint"),
RunInterruptRequest(Box<OrchestrationV2TurnItemJsonRunInterruptRequest>) = Some("run_interrupt_request"),
RunInterruptResult(Box<OrchestrationV2TurnItemJsonRunInterruptResult>) = Some("run_interrupt_result"),
SystemNotice(Box<OrchestrationV2TurnItemJsonSystemNotice>) = Some("system_notice"),
Error(Box<OrchestrationV2TurnItemJsonError>) = Some("error"),
Compaction(Box<OrchestrationV2TurnItemJsonCompaction>) = Some("compaction"),
Handoff(Box<OrchestrationV2TurnItemJsonHandoff>) = Some("handoff"),
Fork(Box<OrchestrationV2TurnItemJsonFork>) = Some("fork"),
ThreadCreated(Box<OrchestrationV2TurnItemJsonThreadCreated>) = Some("thread_created"),
SecretRequest(Box<OrchestrationV2TurnItemJsonSecretRequest>) = Some("secret_request"),
LinkRequest(Box<OrchestrationV2TurnItemJsonLinkRequest>) = Some("link_request"),
HandoffRequest(Box<OrchestrationV2TurnItemJsonHandoffRequest>) = Some("handoff_request"),
Subagent(Box<OrchestrationV2TurnItemJsonSubagent>) = Some("subagent"),
DynamicTool(Box<OrchestrationV2TurnItemJsonDynamicTool>) = Some("dynamic_tool"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemJsonNotification {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::Notification,
    pub source: OrchestrationV2NotificationSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_run_id: Option<RunId>,
    pub outcome: MonitorNotificationSourcePullRequestSectionOutcome,
    #[serde(deserialize_with = "de_string_2")]
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threads: Option<Vec<OrchestrationV2ThreadReference>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail_truncated: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemJsonUserMessage {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub created_by: OrchestrationV2Actor,
    pub creation_source: OrchestrationV2CreationSource,
    pub r#type: lit::UserMessage,
    pub message_id: MessageId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduled_task_id: Option<ScheduledTaskId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender_thread_id: Option<ThreadId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_sender: Option<OrchestrationV2LinkedSender>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_compaction: Option<OrchestrationV2IdleCompaction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow_script: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fresh_context: Option<bool>,
    pub input_intent: OrchestrationV2UserMessageInputIntent,
    pub text: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub text_omitted: Option<lit::True>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<OrchestrationMessageContext>,
    pub attachments: Vec<ChatAttachment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_switch: Option<OrchestrationV2ModelSwitch>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemJsonAssistantMessage {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::AssistantMessage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<OrchestrationV2TurnItemAssistantMessagePhase>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery: Option<lit::Async>,
    pub message_id: MessageId,
    pub text: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub text_omitted: Option<lit::True>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachments: Option<Vec<ChatAttachment>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_sizes: Option<IndexMap<String, AssetImageDimensions>>,
    pub streaming: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemJsonReasoning {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::Reasoning,
    pub text: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub text_omitted: Option<lit::True>,
    pub streaming: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemJsonProposedPlan {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::ProposedPlan,
    pub plan_id: PlanId,
    pub markdown: String,
    pub streaming: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemJsonTodoList {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::TodoList,
    pub plan_id: PlanId,
    pub steps: Vec<OrchestrationV2PlanStep>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub explanation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemJsonUserInputRequest {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::UserInputRequest,
    pub request_id: RuntimeRequestId,
    pub questions: Vec<OrchestrationV2UserInputQuestion>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question_answer: Option<UserInputAttachmentAnswerPayload>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answered_by: Option<OrchestrationV2ThreadReference>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_mode: Option<lit::Message>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemJsonFileChange {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::FileChange,
    #[serde(deserialize_with = "de_string_2")]
    pub file_name: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub additions: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub deletions: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_str: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_str: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_str: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<OrchestrationV2FileOperation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changes: Option<Vec<OrchestrationV2FileChangeDetail>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemJsonCommandExecution {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::CommandExecution,
    pub input: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_omitted: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_indicates_failure: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_i64"
    )]
    pub exit_code: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monitor: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completion_wake: Option<lit::Always>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemJsonFileSearch {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::FileSearch,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub results: Option<Vec<OrchestrationV2FileSearchResult>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemJsonWebSearch {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::WebSearch,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub patterns: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub results: Option<Vec<OrchestrationV2WebSearchResult>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemJsonApprovalRequest {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::ApprovalRequest,
    pub request_id: RuntimeRequestId,
    pub request_kind: ProviderRequestKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_access_override: Option<ProviderApprovalFullAccessOverride>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub push_hooks: Option<ProviderApprovalPushHooks>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<Vec<ProviderApprovalOption>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemJsonCheckpoint {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::Checkpoint,
    pub checkpoint_id: CheckpointId,
    pub scope_id: CheckpointScopeId,
    pub files: Vec<OrchestrationV2CheckpointFileSummary>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub files_total: Option<OrchestrationV2CheckpointFileTotals>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub files_omitted: Option<lit::True>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemJsonRunInterruptRequest {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::RunInterruptRequest,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped_by: Option<OrchestrationV2ThreadReference>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub unresponsive_at: Option<DateTimeUtc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemJsonRunInterruptResult {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::RunInterruptResult,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemJsonSystemNotice {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::SystemNotice,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<OrchestrationV2TurnItemSystemNoticeLevel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp_sign_in: Option<OrchestrationV2TurnItemSystemNoticeMcpSignIn>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemJsonError {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::Error,
    pub failure: OrchestrationV2ProviderFailure,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry: Option<OrchestrationV2ProviderRetry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemJsonCompaction {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::Compaction,
    #[serde(deserialize_with = "de::required")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub before_token_count: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub after_token_count: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemJsonHandoff {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::Handoff,
    pub context_handoff_id: ContextHandoffId,
    pub from_provider_thread_ids: Vec<ProviderThreadId>,
    pub to_provider_thread_id: ProviderThreadId,
    pub from_provider_instance_ids: Vec<ProviderInstanceId>,
    pub to_provider_instance_id: ProviderInstanceId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_model_selections: Option<Vec<ModelSelection>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_model: Option<String>,
    pub strategy: OrchestrationV2ContextHandoffStrategy,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemJsonFork {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::Fork,
    pub source: OrchestrationV2TurnItemJsonForkSource,
    pub target_thread_id: ThreadId,
}

tagged_union! {
pub enum OrchestrationV2TurnItemJsonForkSource: "type" {
Run(OrchestrationV2TurnItemJsonForkSourceRun) = Some("run"),
Node(OrchestrationV2TurnItemJsonForkSourceNode) = Some("node"),
ProviderThread(OrchestrationV2TurnItemJsonForkSourceProviderThread) = Some("provider_thread"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemJsonForkSourceRun {
    pub r#type: lit::Run,
    pub thread_id: ThreadId,
    pub run_id: RunId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemJsonForkSourceNode {
    pub r#type: lit::Node,
    pub node_id: NodeId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemJsonForkSourceProviderThread {
    pub r#type: lit::ProviderThread,
    pub provider_thread_id: ProviderThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_turn_id: Option<ProviderTurnId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemJsonThreadCreated {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::ThreadCreated2,
    pub target_thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub target_run_id: Option<RunId>,
    pub target_provider_instance_id: ProviderInstanceId,
    #[serde(deserialize_with = "de_string_2")]
    pub target_model: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemJsonSecretRequest {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::SecretRequest,
    #[serde(deserialize_with = "de_string_2")]
    pub label: String,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery: Option<lit::File>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fields: Option<Vec<OrchestrationV2SecretRequestField>>,
    pub secret_status: OrchestrationV2SecretRequestStatus,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemJsonLinkRequest {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::LinkRequest,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub url: Option<String>,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment_id: Option<EnvironmentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_access: Option<AuthMcpClientAccess>,
    pub link_status: OrchestrationV2LinkRequestStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_environment_id: Option<EnvironmentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_access: Option<AuthMcpClientAccess>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemJsonHandoffRequest {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::HandoffRequest,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment_id: Option<EnvironmentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<ProjectId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation_prompt: Option<String>,
    pub handoff_status: OrchestrationV2HandoffRequestStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepted_environment_id: Option<EnvironmentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepted_label: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub accepted_handoff_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemJsonSubagent {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::Subagent,
    pub subagent_id: NodeId,
    pub origin: OrchestrationV2SubagentOrigin,
    pub driver: ProviderDriverKind,
    pub provider_instance_id: ProviderInstanceId,
    #[serde(deserialize_with = "de::required")]
    pub child_thread_id: Option<ThreadId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_child: Option<OrchestrationV2RemoteTaskChild>,
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub result: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub prompt_omitted: Option<lit::True>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub result_omitted: Option<lit::True>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2TurnItemJsonDynamicTool {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_work: Option<OrchestrationV2TurnItemNotificationDeferredWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_non_execution_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_surface: Option<ToolActivitySurface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_icon: Option<ToolActivityIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_source: Option<ToolActivitySource>,
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de::required")]
    pub node_id: Option<NodeId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_thread_id: Option<ProviderThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub provider_turn_id: Option<ProviderTurnId>,
    #[serde(deserialize_with = "de::required")]
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    #[serde(deserialize_with = "de::required")]
    pub parent_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub r#type: lit::DynamicTool,
    #[serde(deserialize_with = "de_option_string")]
    pub tool_name: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub viewed_image_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewed_image_dimensions: Option<AssetImageDimensions>,
    pub input: Value,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub output: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_omitted: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_expired: Option<lit::True>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventJsonPlanUpdated {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::PlanUpdated,
    pub payload: OrchestrationV2PlanArtifact,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventJsonCheckpointScopeCreated {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::CheckpointScopeCreated,
    pub payload: OrchestrationV2CheckpointScopeJson,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventJsonCheckpointCaptured {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::CheckpointCaptured,
    pub payload: OrchestrationV2CheckpointJson,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventJsonCheckpointRollbackRequested {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::CheckpointRollbackRequested,
    pub payload: OrchestrationV2CheckpointRollbackRequestJson,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventJsonContextHandoffUpdated {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::ContextHandoffUpdated,
    pub payload: OrchestrationV2ContextHandoffJson,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventJsonContextTransferCreated {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::ContextTransferCreated,
    pub payload: OrchestrationV2ContextTransferJson,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2DomainEventJsonContextTransferUpdated {
    pub id: EventId,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<ProviderDriverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event_id: Option<RawEventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<lit::True>,
    pub occurred_at: DateTimeUtc,
    pub r#type: lit::ContextTransferUpdated,
    pub payload: OrchestrationV2ContextTransferJson,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ForceStopThreadError {
    #[serde(rename = "_tag")]
    pub tag: lit::OrchestrationV2ForceStopThreadError,
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<lit::Superseded>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub cause: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ForceStopThreadInput {
    pub thread_id: ThreadId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub run_id: Option<RunId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ForceStopThreadResult {
    pub outcome: OrchestrationV2ForceStopThreadResultOutcome,
    pub shared_with_thread_ids: Vec<ThreadId>,
}

string_enum! {
pub enum OrchestrationV2ForceStopThreadResultOutcome {
Killed = "killed",
Released = "released",
Releasing = "releasing",
Shared = "shared",
}
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2GetArchivedShellSnapshotInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub compact_shell: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub compact_ids: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2GetNativeChildWorkError {
    #[serde(rename = "_tag")]
    pub tag: lit::OrchestrationV2GetNativeChildWorkError,
    pub thread_id: ThreadId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub cause: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2GetNativeChildWorkInput {
    pub thread_id: ThreadId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2GetNativeChildWorkResult {
    pub children: Vec<OrchestrationV2NativeChildWork>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2NativeChildWork {
    #[serde(deserialize_with = "de_string_2")]
    pub conversation_id: String,
    pub role: String,
    pub prompt: String,
    #[serde(deserialize_with = "de::required")]
    pub steps: Option<Vec<OrchestrationV2NativeChildStep>>,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2NativeChildStep {
    #[serde(deserialize_with = "de_u64_2")]
    pub index: u64,
    pub r#type: String,
    #[serde(deserialize_with = "de::required")]
    pub status: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub text: Option<String>,
    pub tool_calls: Vec<OrchestrationV2NativeChildStepToolCallsItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2NativeChildStepToolCallsItem {
    pub name: String,
    pub input: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2GetOlderSettledThreadsInput {
    pub before: OrchestrationV2OlderSettledCursor,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub project_ids: Option<Vec<ProjectId>>,
    #[serde(deserialize_with = "de_u64_3")]
    pub limit: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub compact_shell: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub compact_ids: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2OlderSettledCursor {
    pub settled_at: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub thread_id: Option<ThreadId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2GetShellSnapshotError {
    #[serde(rename = "_tag")]
    pub tag: lit::OrchestrationV2GetShellSnapshotError,
    pub message: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub cause: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2GetThreadFamilyInput {
    pub thread_id: ThreadId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub compact_shell: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub compact_ids: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2GetThreadProjectionError {
    #[serde(rename = "_tag")]
    pub tag: lit::OrchestrationV2GetThreadProjectionError,
    pub thread_id: ThreadId,
    pub message: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub cause: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2GetThreadProjectionInput {
    pub thread_id: ThreadId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub accept_pruned_off_window_messages: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub fields: Option<Vec<OrchestrationV2GetThreadProjectionInputFieldsItem>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub subagent_id: Option<NodeId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub omit_checkpoint_files: Option<bool>,
}

string_enum! {
pub enum OrchestrationV2GetThreadProjectionInputFieldsItem {
Runs = "runs",
Attempts = "attempts",
Nodes = "nodes",
Subagents = "subagents",
ProviderSessions = "providerSessions",
ProviderThreads = "providerThreads",
ProviderTurns = "providerTurns",
RuntimeRequests = "runtimeRequests",
Messages = "messages",
Plans = "plans",
TurnItems = "turnItems",
CheckpointScopes = "checkpointScopes",
Checkpoints = "checkpoints",
ContextHandoffs = "contextHandoffs",
ContextTransfers = "contextTransfers",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2GetThreadTitlesInput {
    pub thread_ids: Vec<ThreadId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2GetTurnItemInput {
    pub thread_id: ThreadId,
    pub item_id: TurnItemId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2GetTurnItemResult {
    #[serde(deserialize_with = "de::required")]
    pub item: Option<OrchestrationV2TurnItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2GetWorkflowScriptInput {
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de_string_2")]
    pub script_path: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2GetWorkflowScriptResult {
    #[serde(deserialize_with = "de_string_2")]
    pub script_path: String,
    pub contents: String,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2GetWorktreeThreadIdsInput {
    #[serde(deserialize_with = "de_string_2")]
    pub worktree_path: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2LatestVisibleMessageSummaryJson {
    pub id: MessageId,
    pub role: OrchestrationV2LatestVisibleMessageSummaryRole,
    pub text: String,
    pub updated_at: DateTimeUtc,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2OlderSettledCount {
    pub project_id: ProjectId,
    #[serde(deserialize_with = "de_u64_2")]
    pub count: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2OlderSettledThreads {
    pub before: String,
    #[serde(deserialize_with = "de_u64_2")]
    pub as_of_sequence: u64,
    pub counts: Vec<OrchestrationV2OlderSettledCount>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self")]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2OlderSettledThreadsPage {
    #[serde(deserialize_with = "de_u64_2")]
    pub snapshot_sequence: u64,
    pub threads: Vec<OrchestrationV2ThreadShell>,
    pub counts: Vec<OrchestrationV2OlderSettledCount>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub compact_shell: Option<lit::True>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub id_table: Option<lit::True>,
}
wire_form!(
    OrchestrationV2OlderSettledThreadsPage,
    wire::OLDER_SETTLED_THREADS_PAGE
);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2PendingRuntimeRequestSummaryJson {
    pub id: RuntimeRequestId,
    pub kind: OrchestrationV2PendingRuntimeRequestSummaryKind,
    pub created_at: DateTimeUtc,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocking: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_only: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ProjectedTurnItem {
    #[serde(deserialize_with = "de_u64_2")]
    pub position: u64,
    pub visibility: OrchestrationV2ProjectedTurnItemVisibility,
    pub source_thread_id: ThreadId,
    pub source_item_id: TurnItemId,
    pub item: OrchestrationV2TurnItem,
}

string_enum! {
pub enum OrchestrationV2ProjectedTurnItemVisibility {
Local = "local",
Inherited = "inherited",
Synthetic = "synthetic",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ProjectedTurnItemJson {
    #[serde(deserialize_with = "de_u64_2")]
    pub position: u64,
    pub visibility: OrchestrationV2ProjectedTurnItemVisibility,
    pub source_thread_id: ThreadId,
    pub source_item_id: TurnItemId,
    pub item: OrchestrationV2TurnItemJson,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2PromptSuggestion {
    pub run_id: RunId,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2SearchThreadError {
    #[serde(rename = "_tag")]
    pub tag: lit::OrchestrationV2SearchThreadError,
    pub cause: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2SearchThreadInput {
    pub thread_id: ThreadId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub theme: Option<OrchestrationV2SearchThreadInputTheme>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_orchestration_v2_search_threa"
    )]
    pub skills: Option<Vec<OrchestrationV2SearchThreadInputSkillsItem>>,
    #[serde(deserialize_with = "de_string_12")]
    pub query: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5_3"
    )]
    pub none_selected_label: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2_3"
    )]
    pub index: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_i64_2"
    )]
    pub offset: Option<i64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub start: Option<OrchestrationV2SearchThreadInputStart>,
}

string_enum! {
pub enum OrchestrationV2SearchThreadInputTheme {
Dark = "dark",
Light = "light",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2SearchThreadInputSkillsItem {
    #[serde(deserialize_with = "de_string_13")]
    pub name: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5_2"
    )]
    pub display_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2SearchThreadInputStart {
    #[serde(deserialize_with = "de_string_2")]
    pub entry_id: String,
    #[serde(deserialize_with = "de_u64_2")]
    pub occurrence: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub near: Option<OrchestrationV2SearchThreadInputStartNear>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2SearchThreadInputStartNear {
    #[serde(deserialize_with = "de_string_14")]
    pub before: String,
    #[serde(deserialize_with = "de_string_14")]
    pub after: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2SearchThreadResult {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub complete: Option<bool>,
    #[serde(deserialize_with = "de_u64_2")]
    pub snapshot_sequence: u64,
    #[serde(deserialize_with = "de_u64_2")]
    pub total_matches: u64,
    #[serde(deserialize_with = "de_u64_2")]
    pub active_index: u64,
    #[serde(deserialize_with = "de::required")]
    pub r#match: Option<OrchestrationV2ThreadFindMatch>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_orchestration_v2_search_threa_2"
    )]
    pub navigation: Option<Vec<OrchestrationV2SearchThreadResultNavigationItem>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadFindMatch {
    #[serde(deserialize_with = "de_string_2")]
    pub entry_id: String,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub occurrence: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2SearchThreadResultNavigationItem {
    #[serde(deserialize_with = "de_string_2")]
    pub entry_id: String,
    #[serde(deserialize_with = "de::required")]
    pub run_id: Option<RunId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub start_index: u64,
    #[serde(deserialize_with = "de_u64_2")]
    pub count: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2SearchThreadsInput {
    #[serde(deserialize_with = "de_string_15")]
    pub query: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_3_2"
    )]
    pub limit: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub older_settled_before: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub project_ids: Option<Vec<ProjectId>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub environment_label: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub titles_only: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2SearchThreadsResult {
    pub matches: Vec<OrchestrationThreadSearchMatch>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2_3"
    )]
    pub snapshot_sequence: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub threads: Option<Vec<OrchestrationV2ThreadShell>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self")]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ShellHttpSnapshot {
    #[serde(deserialize_with = "de_u64")]
    pub schema_version: u64,
    #[serde(deserialize_with = "de_u64_2")]
    pub snapshot_sequence: u64,
    pub threads: Vec<OrchestrationV2ThreadShell>,
    pub archived_threads: Vec<OrchestrationV2ThreadShell>,
    pub projects: Vec<OrchestrationProjectShell>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub older_settled: Option<OrchestrationV2OlderSettledThreads>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub project_identities: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub compact_shell: Option<lit::True>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub id_table: Option<lit::True>,
}
wire_form!(OrchestrationV2ShellHttpSnapshot, wire::SHELL_HTTP_SNAPSHOT);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ShellResumable {
    pub resumable: lit::True,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ShellSnapshot {
    #[serde(deserialize_with = "de_u64")]
    pub schema_version: u64,
    #[serde(deserialize_with = "de_u64_2")]
    pub snapshot_sequence: u64,
    pub threads: Vec<OrchestrationV2ThreadShell>,
    pub archived_threads: Vec<OrchestrationV2ThreadShell>,
    pub projects: Vec<OrchestrationProjectShell>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub older_settled: Option<OrchestrationV2OlderSettledThreads>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ShellSnapshotJson {
    #[serde(deserialize_with = "de_u64")]
    pub schema_version: u64,
    #[serde(deserialize_with = "de_u64_2")]
    pub snapshot_sequence: u64,
    pub threads: Vec<OrchestrationV2ThreadShellJson>,
    pub archived_threads: Vec<OrchestrationV2ThreadShellJson>,
    pub projects: Vec<OrchestrationProjectShell>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub older_settled: Option<OrchestrationV2OlderSettledThreads>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadShellJson {
    pub created_by: OrchestrationV2Actor,
    pub creation_source: OrchestrationV2CreationSource,
    pub id: ThreadId,
    pub project_id: ProjectId,
    pub title: String,
    pub provider_instance_id: ProviderInstanceId,
    pub model_selection: ModelSelection,
    pub runtime_mode: RuntimeMode,
    pub interaction_mode: ProviderInteractionMode,
    #[serde(deserialize_with = "de_option_string_2")]
    pub branch: Option<String>,
    #[serde(deserialize_with = "de_option_string_3")]
    pub worktree_path: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub linked_pull_request: Option<Option<ThreadLinkedPullRequest>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull_requests: Option<Vec<ThreadPullRequestLink>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub branch_pull_request: Option<Option<ThreadLinkedPullRequest>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issues: Option<Vec<ThreadIssueLink>>,
    pub lineage: OrchestrationV2AppThreadLineage,
    #[serde(deserialize_with = "de::required")]
    pub forked_from: Option<Option<OrchestrationV2AppThreadForkedFrom>>,
    #[serde(deserialize_with = "de::required")]
    pub active_provider_thread_id: Option<ProviderThreadId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_origin: Option<OrchestrationV2ThreadHistoryOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_origin: Option<OrchestrationV2LinkOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegated_from: Option<OrchestrationV2DelegatedFrom>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow_run: Option<OrchestrationV2WorkflowOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff: Option<OrchestrationV2ThreadHandoff>,
    #[serde(deserialize_with = "de::required")]
    pub latest_run_id: Option<RunId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub latest_run_requested_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub latest_run_started_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub latest_run_completed_at: Option<Option<DateTimeUtc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_run_stop_requested: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_run_background_wake: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_run_quiet: Option<bool>,
    #[serde(deserialize_with = "de::required")]
    pub active_run_id: Option<RunId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub activity_run_started_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub activity_run_status: Option<Option<OrchestrationV2ThreadShellActivityRunStatus>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_on_thread_wait: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff_blocked: Option<lit::True>,
    pub status: OrchestrationV2ShellThreadStatus,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub last_error: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub last_error_class: Option<Option<OrchestrationV2ProviderFailureClass>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub last_error_code: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub usage_limit_reset_at: Option<Option<String>>,
    #[serde(deserialize_with = "de::required")]
    pub pending_runtime_request: Option<OrchestrationV2PendingRuntimeRequestSummaryJson>,
    #[serde(deserialize_with = "de::required")]
    pub latest_visible_message: Option<OrchestrationV2LatestVisibleMessageSummaryJson>,
    #[serde(deserialize_with = "de::required")]
    pub latest_user_message_at: Option<DateTimeUtc>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub latest_user_authored_message_at: Option<Option<DateTimeUtc>>,
    pub has_actionable_proposed_plan: bool,
    #[serde(
        default,
        deserialize_with = "de_null_default_vec_orchestration_v2_pending_background_"
    )]
    pub pending_background_tasks: Vec<OrchestrationV2PendingBackgroundTask>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub running_subagent_count: Option<u64>,
    #[serde(default, deserialize_with = "de_null_default_vec_provider_instance_id")]
    pub provider_instance_history: Vec<ProviderInstanceId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub goal: Option<Option<OrchestrationV2ProviderGoal>>,
    #[serde(deserialize_with = "de_u64_2")]
    pub item_count: u64,
    #[serde(deserialize_with = "de_u64_2")]
    pub visible_item_count: u64,
    pub created_at: DateTimeUtc,
    pub updated_at: DateTimeUtc,
    #[serde(deserialize_with = "de::required")]
    pub archived_at: Option<DateTimeUtc>,
    #[serde(deserialize_with = "de::required")]
    pub settled_override: Option<OrchestrationV2AppThreadSettledOverride>,
    #[serde(deserialize_with = "de::required")]
    pub settled_at: Option<DateTimeUtc>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub unsettled_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub snoozed_until: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub snoozed_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub limit_recovery: Option<Option<OrchestrationV2LimitRecovery>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub pinned_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub auto_settle_disabled_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_string"
    )]
    pub pin_order_key: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_string"
    )]
    pub active_order_key: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub active_order_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub tags: Option<StoredThreadTags>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub group: Option<Option<ThreadGroup>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_overrides: Option<ThreadToolOverrides>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub last_visited_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_lenient_option_option_orchestration_v2_thread_op"
    )]
    pub opens: Option<Option<OrchestrationV2ThreadOpens>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub title_regeneration: Option<Option<OrchestrationV2ThreadShellJsonTitleRegeneration>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub last_title_regeneration:
        Option<Option<OrchestrationV2ThreadShellJsonLastTitleRegeneration>>,
    #[serde(deserialize_with = "de::required")]
    pub deleted_at: Option<DateTimeUtc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadShellJsonTitleRegeneration {
    pub request_id: CommandId,
    pub started_at: DateTimeUtc,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadShellJsonLastTitleRegeneration {
    pub status: ThreadTitleRegenerationStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    pub request_id: CommandId,
    pub completed_at: DateTimeUtc,
}

tagged_union! {
pub enum OrchestrationV2ShellStreamItem: "kind" {
Synchronized(OrchestrationV2ShellStreamItemSynchronized) = Some("synchronized"),
SnapshotRequired(OrchestrationV2ShellStreamItemSnapshotRequired) = Some("snapshot-required"),
Cursor(OrchestrationV2ShellStreamItemCursor) = Some("cursor"),
Snapshot(Box<OrchestrationV2ShellStreamItemSnapshot>) = Some("snapshot"),
ProjectUpdated(Box<OrchestrationV2ShellStreamItemProjectUpdated>) = Some("project.updated"),
ProjectRemoved(OrchestrationV2ShellStreamItemProjectRemoved) = Some("project.removed"),
ThreadUpdated(Box<OrchestrationV2ShellStreamItemThreadUpdated>) = Some("thread.updated"),
ThreadPatched(Box<OrchestrationV2ShellStreamItemThreadPatched>) = Some("thread.patched"),
ThreadRemoved(OrchestrationV2ShellStreamItemThreadRemoved) = Some("thread.removed"),
}
wire wire::SHELL_STREAM_ITEM;
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ShellStreamItemSynchronized {
    pub kind: lit::Synchronized,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2_3"
    )]
    pub through_sequence: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ShellStreamItemSnapshotRequired {
    pub kind: lit::SnapshotRequired,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ShellStreamItemCursor {
    pub kind: lit::Cursor,
    #[serde(deserialize_with = "de_u64_2")]
    pub sequence: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ShellStreamItemSnapshot {
    pub kind: lit::Snapshot,
    pub snapshot: OrchestrationV2ShellSnapshot,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub resolved_repository_identity_roots: Option<Vec<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub compact_shell: Option<lit::True>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub id_table: Option<lit::True>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ShellStreamItemProjectUpdated {
    pub kind: lit::ProjectUpdated,
    #[serde(deserialize_with = "de_u64_2")]
    pub sequence: u64,
    pub project: OrchestrationProjectShell,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub compact_shell: Option<lit::True>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ShellStreamItemProjectRemoved {
    pub kind: lit::ProjectRemoved,
    #[serde(deserialize_with = "de_u64_2")]
    pub sequence: u64,
    pub project_id: ProjectId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ShellStreamItemThreadUpdated {
    pub kind: lit::ThreadUpdated,
    #[serde(deserialize_with = "de_u64_2")]
    pub sequence: u64,
    pub location: OrchestrationV2ShellStreamItemThreadUpdatedLocation,
    pub thread: OrchestrationV2ThreadShell,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub compact_shell: Option<lit::True>,
}

string_enum! {
pub enum OrchestrationV2ShellStreamItemThreadUpdatedLocation {
Active = "active",
Archive = "archive",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ShellStreamItemThreadPatched {
    pub kind: lit::ThreadPatched,
    #[serde(deserialize_with = "de_u64_2")]
    pub sequence: u64,
    pub location: OrchestrationV2ShellStreamItemThreadUpdatedLocation,
    pub thread_id: ThreadId,
    pub patch: OrchestrationV2ThreadShellPatch,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadShellPatch {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub created_by: Option<OrchestrationV2Actor>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub creation_source: Option<OrchestrationV2CreationSource>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub project_id: Option<ProjectId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub title: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub model_selection: Option<ModelSelection>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub runtime_mode: Option<RuntimeMode>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub interaction_mode: Option<ProviderInteractionMode>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_string_2"
    )]
    pub branch: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_string_3"
    )]
    pub worktree_path: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub linked_pull_request: Option<Option<ThreadLinkedPullRequest>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull_requests: Option<Vec<ThreadPullRequestLink>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub branch_pull_request: Option<Option<ThreadLinkedPullRequest>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issues: Option<Vec<ThreadIssueLink>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub lineage: Option<OrchestrationV2AppThreadLineage>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub forked_from: Option<Option<Option<OrchestrationV2AppThreadForkedFrom>>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub active_provider_thread_id: Option<Option<ProviderThreadId>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_origin: Option<OrchestrationV2ThreadHistoryOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_origin: Option<OrchestrationV2LinkOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegated_from: Option<OrchestrationV2DelegatedFrom>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow_run: Option<OrchestrationV2WorkflowOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff: Option<OrchestrationV2ThreadHandoff>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub latest_run_id: Option<Option<RunId>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub latest_run_requested_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub latest_run_started_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub latest_run_completed_at: Option<Option<DateTimeUtc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_run_stop_requested: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_run_background_wake: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_run_quiet: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub active_run_id: Option<Option<RunId>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub activity_run_started_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub activity_run_status: Option<Option<OrchestrationV2ThreadShellActivityRunStatus>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_on_thread_wait: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff_blocked: Option<lit::True>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub status: Option<OrchestrationV2ShellThreadStatus>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub last_error: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub last_error_class: Option<Option<OrchestrationV2ProviderFailureClass>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub last_error_code: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub usage_limit_reset_at: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub pending_runtime_request: Option<Option<OrchestrationV2PendingRuntimeRequestSummary>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub latest_visible_message: Option<Option<OrchestrationV2LatestVisibleMessageSummary>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub latest_user_message_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub latest_user_authored_message_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub has_actionable_proposed_plan: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub pending_background_tasks: Option<Vec<OrchestrationV2PendingBackgroundTask>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub running_subagent_count: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub provider_instance_history: Option<Vec<ProviderInstanceId>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub goal: Option<Option<OrchestrationV2ProviderGoal>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2_3"
    )]
    pub item_count: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2_3"
    )]
    pub visible_item_count: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub created_at: Option<DateTimeUtc>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub updated_at: Option<DateTimeUtc>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub archived_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub settled_override: Option<Option<OrchestrationV2AppThreadSettledOverride>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub settled_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub unsettled_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub snoozed_until: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub snoozed_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub limit_recovery: Option<Option<OrchestrationV2LimitRecovery>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub pinned_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub auto_settle_disabled_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_string"
    )]
    pub pin_order_key: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_string"
    )]
    pub active_order_key: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub active_order_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub tags: Option<StoredThreadTags>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub group: Option<Option<ThreadGroup>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_overrides: Option<ThreadToolOverrides>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub last_visited_at: Option<Option<DateTimeUtc>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_lenient_option_option_orchestration_v2_thread_op"
    )]
    pub opens: Option<Option<OrchestrationV2ThreadOpens>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub title_regeneration: Option<Option<OrchestrationV2ThreadShellTitleRegeneration>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub last_title_regeneration: Option<Option<OrchestrationV2AppThreadLastTitleRegeneration>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deleted_at: Option<Option<DateTimeUtc>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ShellStreamItemThreadRemoved {
    pub kind: lit::ThreadRemoved,
    #[serde(deserialize_with = "de_u64_2")]
    pub sequence: u64,
    pub location: OrchestrationV2ShellStreamItemThreadUpdatedLocation,
    pub thread_id: ThreadId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2StopWorkflowError {
    #[serde(rename = "_tag")]
    pub tag: lit::OrchestrationV2StopWorkflowError,
    pub thread_id: ThreadId,
    pub subagent_id: NodeId,
    pub reason: OrchestrationV2StopWorkflowErrorReason,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub cause: Option<Value>,
}

string_enum! {
pub enum OrchestrationV2StopWorkflowErrorReason {
NotRunning = "not-running",
Unsupported = "unsupported",
Unavailable = "unavailable",
StopFailed = "stop-failed",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2StopWorkflowInput {
    pub thread_id: ThreadId,
    pub subagent_id: NodeId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2StoredEvent {
    #[serde(deserialize_with = "de_u64_2")]
    pub sequence: u64,
    #[serde(deserialize_with = "de::required")]
    pub command_id: Option<CommandId>,
    pub event: OrchestrationV2DomainEvent,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2SubscribeCommandOutputInput {
    pub thread_id: ThreadId,
    pub item_id: TurnItemId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2SubscribePromptSuggestionInput {
    pub thread_id: ThreadId,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2SubscribeShellInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2_3"
    )]
    pub after_sequence: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub http_snapshot_fallback: Option<lit::True>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub known_project_identities: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub request_completion_marker: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub omit_idle_subagents: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub omit_older_settled: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub compact_shell: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub compact_ids: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub accept_shell_deltas: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2SubscribeThreadInput {
    pub thread_id: ThreadId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2_3"
    )]
    pub after_sequence: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub request_completion_marker: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub accept_bounded_snapshot: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub accept_deferred_work: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub accept_deferred_turns: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub accept_compact_turn_items: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub accept_deduped_bodies: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub accept_compact_ids: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub accept_text_deltas: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub accept_compact_item_bodies: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub accept_pruned_off_window_messages: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub accept_history_gap: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self")]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadBoundedSnapshot {
    #[serde(deserialize_with = "de_u64_2")]
    pub snapshot_sequence: u64,
    pub projection: OrchestrationV2ThreadProjection,
    #[serde(deserialize_with = "de_option_string")]
    pub history_cursor: Option<String>,
    pub has_more_history: bool,
    #[serde(deserialize_with = "de_option_u64_2_2")]
    pub latest_local_turn_ordinal: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_6"
    )]
    pub history_gap_cursor: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub turn_items_omit_local_visible: Option<lit::True>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub id_table: Option<lit::True>,
}
wire_form!(
    OrchestrationV2ThreadBoundedSnapshot,
    wire::THREAD_BOUNDED_SNAPSHOT
);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadProjection {
    pub thread: OrchestrationV2AppThread,
    pub runs: Vec<OrchestrationV2Run>,
    pub attempts: Vec<OrchestrationV2RunAttempt>,
    pub nodes: Vec<OrchestrationV2ExecutionNode>,
    pub subagents: Vec<OrchestrationV2Subagent>,
    pub provider_sessions: Vec<OrchestrationV2ProviderSession>,
    pub provider_threads: Vec<OrchestrationV2ProviderThread>,
    pub provider_turns: Vec<OrchestrationV2ProviderTurn>,
    pub runtime_requests: Vec<OrchestrationV2RuntimeRequest>,
    pub messages: Vec<OrchestrationV2ConversationMessage>,
    pub plans: Vec<OrchestrationV2PlanArtifact>,
    #[serde(deserialize_with = "de_plain_vec_orchestration_v2_thread_projection_t")]
    pub turn_items: Vec<OrchestrationV2ThreadProjectionTurnItemsItem>,
    pub checkpoint_scopes: Vec<OrchestrationV2CheckpointScope>,
    pub checkpoints: Vec<OrchestrationV2Checkpoint>,
    pub context_handoffs: Vec<OrchestrationV2ContextHandoff>,
    pub context_transfers: Vec<OrchestrationV2ContextTransfer>,
    #[serde(deserialize_with = "de_plain_vec_orchestration_v2_projected_turn_item")]
    pub visible_turn_items: Vec<OrchestrationV2ProjectedTurnItem>,
    pub updated_at: DateTimeUtc,
}

tagged_union! {
pub enum OrchestrationV2ThreadProjectionTurnItemsItem: "type" {
Notification(Box<OrchestrationV2TurnItemNotification>) = Some("notification"),
UserMessage(Box<OrchestrationV2TurnItemUserMessage>) = Some("user_message"),
AssistantMessage(Box<OrchestrationV2TurnItemAssistantMessage>) = Some("assistant_message"),
Reasoning(Box<OrchestrationV2TurnItemReasoning>) = Some("reasoning"),
ProposedPlan(Box<OrchestrationV2TurnItemProposedPlan>) = Some("proposed_plan"),
TodoList(Box<OrchestrationV2TurnItemTodoList>) = Some("todo_list"),
UserInputRequest(Box<OrchestrationV2TurnItemUserInputRequest>) = Some("user_input_request"),
FileChange(Box<OrchestrationV2TurnItemFileChange>) = Some("file_change"),
CommandExecution(Box<OrchestrationV2TurnItemCommandExecution>) = Some("command_execution"),
FileSearch(Box<OrchestrationV2TurnItemFileSearch>) = Some("file_search"),
WebSearch(Box<OrchestrationV2TurnItemWebSearch>) = Some("web_search"),
ApprovalRequest(Box<OrchestrationV2TurnItemApprovalRequest>) = Some("approval_request"),
Checkpoint(Box<OrchestrationV2TurnItemCheckpoint>) = Some("checkpoint"),
RunInterruptRequest(Box<OrchestrationV2TurnItemRunInterruptRequest>) = Some("run_interrupt_request"),
RunInterruptResult(Box<OrchestrationV2TurnItemRunInterruptResult>) = Some("run_interrupt_result"),
SystemNotice(Box<OrchestrationV2TurnItemSystemNotice>) = Some("system_notice"),
Error(Box<OrchestrationV2TurnItemError>) = Some("error"),
Compaction(Box<OrchestrationV2TurnItemCompaction>) = Some("compaction"),
Handoff(Box<OrchestrationV2TurnItemHandoff>) = Some("handoff"),
Fork(Box<OrchestrationV2TurnItemFork>) = Some("fork"),
ThreadCreated(Box<OrchestrationV2TurnItemThreadCreated>) = Some("thread_created"),
SecretRequest(Box<OrchestrationV2TurnItemSecretRequest>) = Some("secret_request"),
LinkRequest(Box<OrchestrationV2TurnItemLinkRequest>) = Some("link_request"),
HandoffRequest(Box<OrchestrationV2TurnItemHandoffRequest>) = Some("handoff_request"),
Subagent(Box<OrchestrationV2TurnItemSubagent>) = Some("subagent"),
DynamicTool(Box<OrchestrationV2TurnItemDynamicTool>) = Some("dynamic_tool"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadDetailSnapshot {
    #[serde(deserialize_with = "de_u64_2")]
    pub snapshot_sequence: u64,
    pub projection: OrchestrationV2ThreadProjection,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_string"
    )]
    pub history_cursor: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub has_more_history: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_u64"
    )]
    pub latest_local_turn_ordinal: Option<Option<u64>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_6"
    )]
    pub history_gap_cursor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self")]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadFamily {
    #[serde(deserialize_with = "de_u64_2")]
    pub snapshot_sequence: u64,
    pub threads: Vec<OrchestrationV2ThreadShell>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub compact_shell: Option<lit::True>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub id_table: Option<lit::True>,
}
wire_form!(OrchestrationV2ThreadFamily, wire::THREAD_FAMILY);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self")]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadHistoryPage {
    #[serde(deserialize_with = "de_u64_2")]
    pub snapshot_sequence: u64,
    #[serde(deserialize_with = "de_plain_vec_orchestration_v2_projected_turn_item")]
    pub items: Vec<OrchestrationV2ProjectedTurnItem>,
    #[serde(deserialize_with = "de_option_string")]
    pub next_cursor: Option<String>,
    pub has_more_history: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub subagents: Option<Vec<OrchestrationV2Subagent>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub messages: Option<Vec<OrchestrationV2ConversationMessage>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub deferred_turn: Option<lit::True>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub detached: Option<lit::True>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub has_earlier_user_message: Option<lit::True>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub id_table: Option<lit::True>,
}
wire_form!(OrchestrationV2ThreadHistoryPage, wire::THREAD_HISTORY_PAGE);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadLaunchError {
    #[serde(rename = "_tag")]
    pub tag: lit::OrchestrationV2ThreadLaunchError,
    pub command_id: CommandId,
    pub project_id: ProjectId,
    pub message: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub cause: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id_taken: Option<lit::True>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadLaunchInput {
    pub command_id: CommandId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub creation_source: Option<OrchestrationV2CreationSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<ThreadId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reuse_existing_thread: Option<bool>,
    pub project_id: ProjectId,
    #[serde(deserialize_with = "de_string_2")]
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generate_title: Option<bool>,
    pub model_selection: ModelSelection,
    pub runtime_mode: RuntimeMode,
    pub interaction_mode: ProviderInteractionMode,
    pub workspace_strategy: OrchestrationV2ThreadLaunchInputWorkspaceStrategy,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<ThreadGroup>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_message: Option<OrchestrationV2ThreadLaunchInputInitialMessage>,
}

tagged_union! {
pub enum OrchestrationV2ThreadLaunchInputWorkspaceStrategy: "type" {
Root(OrchestrationV2ThreadLaunchWorkspaceStrategyRoot) = Some("root"),
ExistingWorktree(OrchestrationV2ThreadLaunchWorkspaceStrategyExistingWorktree) = Some("existing_worktree"),
Worktree(OrchestrationV2ThreadLaunchInputWorkspaceStrategyWorktree) = Some("worktree"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadLaunchInputWorkspaceStrategyWorktree {
    pub r#type: lit::Worktree,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2_3"
    )]
    pub base_ref: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2_2"
    )]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_from_origin: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_orchestration_v2_thread_launc"
    )]
    pub repositories:
        Option<Vec<OrchestrationV2ThreadLaunchWorkspaceStrategyWorktreeRepositoriesItem>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discovered_optional: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2_3"
    )]
    pub plain_project_base_ref: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadLaunchInputInitialMessage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<MessageId>,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<OrchestrationMessageContext>,
    pub attachments: Vec<ChatAttachment>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadLaunchResult {
    pub thread_id: ThreadId,
    pub projection: OrchestrationV2ThreadProjection,
    pub resumed: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2_3"
    )]
    pub sequence: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadLinkMetadata {
    pub title: String,
    #[serde(deserialize_with = "de::required")]
    pub project_id: Option<ProjectId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadProjectionJson {
    pub thread: OrchestrationV2AppThreadJson,
    pub runs: Vec<OrchestrationV2RunJson>,
    pub attempts: Vec<OrchestrationV2RunAttemptJson>,
    pub nodes: Vec<OrchestrationV2ExecutionNodeJson>,
    pub subagents: Vec<OrchestrationV2SubagentJson>,
    pub provider_sessions: Vec<OrchestrationV2ProviderSessionJson>,
    pub provider_threads: Vec<OrchestrationV2ProviderThreadJson>,
    pub provider_turns: Vec<OrchestrationV2ProviderTurnJson>,
    pub runtime_requests: Vec<OrchestrationV2RuntimeRequestJson>,
    pub messages: Vec<OrchestrationV2ConversationMessageJson>,
    pub plans: Vec<OrchestrationV2PlanArtifact>,
    #[serde(deserialize_with = "de_plain_vec_orchestration_v2_thread_projection_j")]
    pub turn_items: Vec<OrchestrationV2ThreadProjectionJsonTurnItemsItem>,
    pub checkpoint_scopes: Vec<OrchestrationV2CheckpointScopeJson>,
    pub checkpoints: Vec<OrchestrationV2CheckpointJson>,
    pub context_handoffs: Vec<OrchestrationV2ContextHandoffJson>,
    pub context_transfers: Vec<OrchestrationV2ContextTransferJson>,
    #[serde(deserialize_with = "de_plain_vec_orchestration_v2_projected_turn_item_2")]
    pub visible_turn_items: Vec<OrchestrationV2ProjectedTurnItemJson>,
    pub updated_at: DateTimeUtc,
}

tagged_union! {
pub enum OrchestrationV2ThreadProjectionJsonTurnItemsItem: "type" {
Notification(Box<OrchestrationV2TurnItemJsonNotification>) = Some("notification"),
UserMessage(Box<OrchestrationV2TurnItemJsonUserMessage>) = Some("user_message"),
AssistantMessage(Box<OrchestrationV2TurnItemJsonAssistantMessage>) = Some("assistant_message"),
Reasoning(Box<OrchestrationV2TurnItemJsonReasoning>) = Some("reasoning"),
ProposedPlan(Box<OrchestrationV2TurnItemJsonProposedPlan>) = Some("proposed_plan"),
TodoList(Box<OrchestrationV2TurnItemJsonTodoList>) = Some("todo_list"),
UserInputRequest(Box<OrchestrationV2TurnItemJsonUserInputRequest>) = Some("user_input_request"),
FileChange(Box<OrchestrationV2TurnItemJsonFileChange>) = Some("file_change"),
CommandExecution(Box<OrchestrationV2TurnItemJsonCommandExecution>) = Some("command_execution"),
FileSearch(Box<OrchestrationV2TurnItemJsonFileSearch>) = Some("file_search"),
WebSearch(Box<OrchestrationV2TurnItemJsonWebSearch>) = Some("web_search"),
ApprovalRequest(Box<OrchestrationV2TurnItemJsonApprovalRequest>) = Some("approval_request"),
Checkpoint(Box<OrchestrationV2TurnItemJsonCheckpoint>) = Some("checkpoint"),
RunInterruptRequest(Box<OrchestrationV2TurnItemJsonRunInterruptRequest>) = Some("run_interrupt_request"),
RunInterruptResult(Box<OrchestrationV2TurnItemJsonRunInterruptResult>) = Some("run_interrupt_result"),
SystemNotice(Box<OrchestrationV2TurnItemJsonSystemNotice>) = Some("system_notice"),
Error(Box<OrchestrationV2TurnItemJsonError>) = Some("error"),
Compaction(Box<OrchestrationV2TurnItemJsonCompaction>) = Some("compaction"),
Handoff(Box<OrchestrationV2TurnItemJsonHandoff>) = Some("handoff"),
Fork(Box<OrchestrationV2TurnItemJsonFork>) = Some("fork"),
ThreadCreated(Box<OrchestrationV2TurnItemJsonThreadCreated>) = Some("thread_created"),
SecretRequest(Box<OrchestrationV2TurnItemJsonSecretRequest>) = Some("secret_request"),
LinkRequest(Box<OrchestrationV2TurnItemJsonLinkRequest>) = Some("link_request"),
HandoffRequest(Box<OrchestrationV2TurnItemJsonHandoffRequest>) = Some("handoff_request"),
Subagent(Box<OrchestrationV2TurnItemJsonSubagent>) = Some("subagent"),
DynamicTool(Box<OrchestrationV2TurnItemJsonDynamicTool>) = Some("dynamic_tool"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadShellSnapshot {
    #[serde(deserialize_with = "de_u64")]
    pub schema_version: u64,
    #[serde(deserialize_with = "de_u64_2")]
    pub snapshot_sequence: u64,
    pub threads: Vec<OrchestrationV2ThreadShell>,
    pub archived_threads: Vec<OrchestrationV2ThreadShell>,
}

tagged_union! {
pub enum OrchestrationV2ThreadStreamItem: "kind" {
Synchronized(OrchestrationV2ThreadStreamItemSynchronized) = Some("synchronized"),
Snapshot(Box<OrchestrationV2ThreadStreamItemSnapshot>) = Some("snapshot"),
Event(OrchestrationV2ThreadStreamItemEvent) = Some("event"),
TextDelta(OrchestrationV2ThreadStreamItemTextDelta) = Some("text-delta"),
TextDelta2(OrchestrationV2ThreadStreamItemTextDelta2) = Some("text-delta"),
TextDelta3(OrchestrationV2ThreadStreamItemTextDelta3) = Some("text-delta"),
UnknownEvent(OrchestrationV2UnknownThreadStreamEvent) = Some("event"),
}
wire wire::THREAD_STREAM_ITEM;
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadStreamItemSynchronized {
    pub kind: lit::Synchronized,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadStreamItemSnapshot {
    pub kind: lit::Snapshot,
    #[serde(deserialize_with = "de_u64_2")]
    pub snapshot_sequence: u64,
    pub projection: OrchestrationV2ThreadProjection,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_string"
    )]
    pub history_cursor: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub has_more_history: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_u64"
    )]
    pub latest_local_turn_ordinal: Option<Option<u64>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_6"
    )]
    pub history_gap_cursor: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub turn_items_omit_local_visible: Option<lit::True>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub snapshot_hash: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub id_table: Option<lit::True>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadStreamItemEvent {
    pub kind: lit::Event,
    #[serde(deserialize_with = "de_u64_2")]
    pub sequence: u64,
    pub event: OrchestrationV2DomainEvent,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadStreamItemTextDelta {
    pub kind: lit::TextDelta,
    #[serde(deserialize_with = "de_u64_2")]
    pub sequence: u64,
    pub target: lit::Message,
    pub id: MessageId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub mirror_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub offset: u64,
    pub chunk: String,
    pub occurred_at: DateTimeUtc,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub updated_at: Option<DateTimeUtc>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub mirror_updated_at: Option<DateTimeUtc>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub done: Option<lit::True>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadStreamItemTextDelta2 {
    pub kind: lit::TextDelta,
    #[serde(deserialize_with = "de_u64_2")]
    pub sequence: u64,
    pub target: lit::TurnItem,
    pub id: TurnItemId,
    #[serde(deserialize_with = "de_u64_2")]
    pub offset: u64,
    pub chunk: String,
    pub occurred_at: DateTimeUtc,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub updated_at: Option<DateTimeUtc>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub done: Option<lit::True>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadStreamItemTextDelta3 {
    pub kind: lit::TextDelta,
    #[serde(deserialize_with = "de_u64_2")]
    pub sequence: u64,
    pub target: lit::Plan,
    pub id: PlanId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub mirror_item_id: Option<TurnItemId>,
    #[serde(deserialize_with = "de_u64_2")]
    pub offset: u64,
    pub chunk: String,
    pub occurred_at: DateTimeUtc,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub mirror_updated_at: Option<DateTimeUtc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ThreadTranscript {
    pub thread_id: ThreadId,
    pub title: String,
    pub updated_at: DateTimeUtc,
    pub items: Vec<OrchestrationV2ProjectedTurnItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2WorktreeThreadIds {
    pub thread_ids: Vec<ThreadId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationWorkflowFileError {
    #[serde(rename = "_tag")]
    pub tag: lit::OrchestrationWorkflowFileError,
    pub reason: OrchestrationWorkflowFileErrorReason,
    pub path: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub cause: Option<Value>,
}

string_enum! {
pub enum OrchestrationWorkflowFileErrorReason {
InvalidPath = "invalid-path",
RootUnavailable = "root-unavailable",
NotFound = "not-found",
OutsideRoot = "outside-root",
WrongExtension = "wrong-extension",
NotRegularFile = "not-regular-file",
ChangedDuringRead = "changed-during-read",
ReadFailed = "read-failed",
}
}

tagged_union! {
pub enum ProviderReplayEntry: "type" {
ExpectOutbound(ProviderReplayEntryExpectOutbound) = Some("expect_outbound"),
EmitInbound(ProviderReplayEntryEmitInbound) = Some("emit_inbound"),
RuntimeExit(ProviderReplayEntryRuntimeExit) = Some("runtime_exit"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderReplayEntryExpectOutbound {
    pub r#type: lit::ExpectOutbound,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub label: Option<String>,
    pub frame: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderReplayEntryEmitInbound {
    pub r#type: lit::EmitInbound,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub label: Option<String>,
    pub frame: Value,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub after_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderReplayEntryRuntimeExit {
    pub r#type: lit::RuntimeExit,
    pub status: ProviderReplayEntryRuntimeExitStatus,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub error: Option<Value>,
}

string_enum! {
pub enum ProviderReplayEntryRuntimeExitStatus {
Success = "success",
Error = "error",
Cancelled = "cancelled",
}
}

tagged_union! {
pub enum ProviderReplayNdjsonRecord: "type" {
TranscriptStart(ProviderReplayTranscriptHeader) = Some("transcript_start"),
ProviderReplayEntry(ProviderReplayEntry) = Some("expect_outbound") | Some("emit_inbound") | Some("runtime_exit"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderReplayTranscriptHeader {
    pub r#type: lit::TranscriptStart,
    #[serde(deserialize_with = "de_string_2")]
    pub provider: String,
    #[serde(deserialize_with = "de_string_2")]
    pub protocol: String,
    #[serde(deserialize_with = "de_string_2")]
    pub version: String,
    #[serde(deserialize_with = "de_string_2")]
    pub scenario: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<IndexMap<String, Value>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderReplayTranscript {
    #[serde(deserialize_with = "de_string_2")]
    pub provider: String,
    #[serde(deserialize_with = "de_string_2")]
    pub protocol: String,
    #[serde(deserialize_with = "de_string_2")]
    pub version: String,
    #[serde(deserialize_with = "de_string_2")]
    pub scenario: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<IndexMap<String, Value>>,
    pub entries: Vec<ProviderReplayEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubagentNotificationSource {
    pub kind: lit::Subagent,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub child_thread_id: Option<ThreadId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemNotificationSource {
    pub kind: lit::System,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launched_thread_id: Option<ThreadId>,
}

pub type GoogleAccountVerificationUrl = String;

pub type LenientThreadOpens = Option<OrchestrationV2ThreadOpens>;

pub type OrchestrationV2MessageMediaSizes = IndexMap<String, AssetImageDimensions>;

pub type OrchestrationV2ThreadTitles = IndexMap<ThreadId, String>;

fn check_option_u64(v: &mut Option<u64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::SafeInt, Rule::Ge(1.0)])?;
    }
    Ok(())
}

fn de_option_u64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = <Option<u64>>::deserialize(d)?;
    check_option_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_f64(v: &mut f64) -> check::Checked {
    check::num(*v, &[Rule::Ge(0.0)])?;
    Ok(())
}

fn de_f64<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    let mut value = <f64>::deserialize(d)?;
    check_f64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_vec_orchestration_v2_thread_opens_picks_(
    v: &mut [OrchestrationV2ThreadOpensPicksItem],
) -> check::Checked {
    check::max_items(v.len(), 3)?;
    Ok(())
}

fn de_vec_orchestration_v2_thread_opens_picks_<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<OrchestrationV2ThreadOpensPicksItem>, D::Error> {
    let mut value = <Vec<OrchestrationV2ThreadOpensPicksItem>>::deserialize(d)?;
    check_vec_orchestration_v2_thread_opens_picks_(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Max(32)])?;
    Ok(())
}

fn de_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_2(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank])?;
    Ok(())
}

fn de_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_u64(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(1.0)])?;
    Ok(())
}

fn de_u64<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank])?;
    }
    Ok(())
}

fn de_option_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::required(d)?;
    check_option_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_2(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::TrimAscii, Rule::NonBlank])?;
    }
    Ok(())
}

fn de_option_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::required(d)?;
    check_option_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_3(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::NonBlank])?;
    }
    Ok(())
}

fn de_option_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::required(d)?;
    check_option_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_vec_string(v: &mut Option<Vec<String>>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        for x1 in x0.iter_mut() {
            check::text(x1, &[Rule::TrimAscii, Rule::NonBlank])?;
        }
    }
    Ok(())
}

fn de_option_vec_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<String>>, D::Error> {
    let mut value = <Option<Vec<String>>>::deserialize(d)?;
    check_option_vec_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_option_string(v: &mut Option<Option<String>>) -> check::Checked {
    if let Some(x0) = v.as_mut()
        && let Some(x1) = x0.as_mut()
    {
        check::text(x1, &[Rule::Trim, Rule::NonBlank])?;
    }
    Ok(())
}

fn de_option_option_string<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Option<String>>, D::Error> {
    let mut value = de::some(d)?;
    check_option_option_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_lenient_option_option_orchestration_v2_thread_op<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Option<OrchestrationV2ThreadOpens>>, D::Error> {
    Ok(Some(de::lenient(d, |_| Ok(()))?))
}

fn check_option_string_4(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank, Rule::Max(256)])?;
    }
    Ok(())
}

fn de_option_string_4<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::some(d)?;
    check_option_string_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_3(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(256)])?;
    Ok(())
}

fn de_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_4(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(64)])?;
    Ok(())
}

fn de_string_4<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_5(v: &mut String) -> check::Checked {
    check::text(
        v,
        &[
            Rule::Trim,
            Rule::NonBlank,
            Rule::Max(64),
            Rule::Pattern("^[a-zA-Z0-9_-]+$"),
        ],
    )?;
    Ok(())
}

fn de_string_5<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_5(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_6(v: &mut String) -> check::Checked {
    check::text(
        v,
        &[
            Rule::Trim,
            Rule::NonBlank,
            Rule::Max(80),
            Rule::Pattern("^[^\\p{Cc}]+$"),
        ],
    )?;
    Ok(())
}

fn de_string_6<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_6(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_vec_string(v: &mut [String]) -> check::Checked {
    for x0 in v.iter_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank])?;
    }
    Ok(())
}

fn de_vec_string<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    let mut value = <Vec<String>>::deserialize(d)?;
    check_vec_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_u64_2(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(0.0)])?;
    Ok(())
}

fn de_u64_2<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_null_default_vec_orchestration_v2_pending_background_<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<OrchestrationV2PendingBackgroundTask>, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_default())
}

fn check_option_u64_2(v: &mut Option<u64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::SafeInt, Rule::Ge(0.0)])?;
    }
    Ok(())
}

fn de_option_u64_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = <Option<u64>>::deserialize(d)?;
    check_option_u64_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_null_default_vec_provider_instance_id<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<ProviderInstanceId>, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_default())
}

fn de_option_string_5<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string(&mut value).map_err(D::Error::custom)?;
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

fn de_option_u64_3<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = de::required(d)?;
    check_option_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_7(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Min(1)])?;
    Ok(())
}

fn de_string_7<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_7(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_8(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::NonBlank])?;
    Ok(())
}

fn de_string_8<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_8(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_option_string_6<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::some(d)?;
    check_option_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_option_string_3_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::some(d)?;
    check_option_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_option_string_2_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_9(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::TrimAscii, Rule::NonBlank])?;
    Ok(())
}

fn de_string_9<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_9(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_vec_orchestration_v2_thread_launc(
    v: &mut Option<Vec<OrchestrationV2ThreadLaunchWorkspaceStrategyWorktreeRepositoriesItem>>,
) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::max_items(x0.len(), 128)?;
    }
    Ok(())
}

fn de_option_vec_orchestration_v2_thread_launc<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<
    Option<Vec<OrchestrationV2ThreadLaunchWorkspaceStrategyWorktreeRepositoriesItem>>,
    D::Error,
> {
    let mut value = <Option<
        Vec<OrchestrationV2ThreadLaunchWorkspaceStrategyWorktreeRepositoriesItem>,
    >>::deserialize(d)?;
    check_option_vec_orchestration_v2_thread_launc(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_10(v: &mut String) -> check::Checked {
    check::text(
        v,
        &[
            Rule::Trim,
            Rule::NonBlank,
            Rule::Max(64),
            Rule::Custom(custom::single_line),
        ],
    )?;
    Ok(())
}

fn de_string_10<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_10(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_5(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Max(200)])?;
    }
    Ok(())
}

fn de_option_string_5_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_5(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_option_string_2(v: &mut Option<Option<String>>) -> check::Checked {
    if let Some(x0) = v.as_mut()
        && let Some(x1) = x0.as_mut()
    {
        check::text(x1, &[Rule::TrimAscii, Rule::NonBlank])?;
    }
    Ok(())
}

fn de_option_option_string_2<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Option<String>>, D::Error> {
    let mut value = de::some(d)?;
    check_option_option_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_orchestration_v2_limit_recovery_update(
    v: &OrchestrationV2LimitRecoveryUpdate,
) -> check::Checked {
    custom::recovery_update(v.auto_resume.is_some() || v.snooze.is_some())?;
    Ok(())
}

fn check_string_11(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(4096)])?;
    Ok(())
}

fn de_string_11<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_11(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_6(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank, Rule::Max(128)])?;
    }
    Ok(())
}

fn de_option_string_6_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::required(d)?;
    check_option_string_6(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_7(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(
            x0,
            &[
                Rule::Trim,
                Rule::NonBlank,
                Rule::Max(4096),
                Rule::Pattern(
                    "^https://accounts\\.google\\.com/(?:v3/)?signin/continue\\?[^\\t\\n\\x0B\\x0C\\r \\x{a0}\\x{1680}\\x{2000}-\\x{200a}\\x{2028}\\x{2029}\\x{202f}\\x{205f}\\x{3000}\\x{feff}\\p{Cc}\\\\#]+$",
                ),
            ],
        )?;
    }
    Ok(())
}

fn de_option_string_7<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::some(d)?;
    check_option_string_7(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_index_map_string_vec_user_input_a(
    v: &mut Option<
        IndexMap<String, Vec<UserInputAttachmentAnswerPayloadAttachmentsByQuestionIdValueItem>>,
    >,
) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        for x1 in x0.values_mut() {
            check::max_items(x1.len(), 100)?;
        }
    }
    Ok(())
}

fn de_option_index_map_string_vec_user_input_a<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<
    Option<IndexMap<String, Vec<UserInputAttachmentAnswerPayloadAttachmentsByQuestionIdValueItem>>>,
    D::Error,
> {
    let mut value = <Option<
        IndexMap<String, Vec<UserInputAttachmentAnswerPayloadAttachmentsByQuestionIdValueItem>>,
    >>::deserialize(d)?;
    check_option_index_map_string_vec_user_input_a(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_option_u64_2(v: &mut Option<Option<u64>>) -> check::Checked {
    if let Some(x0) = v.as_mut()
        && let Some(x1) = x0.as_mut()
    {
        check::int(*x1, &[Rule::SafeInt, Rule::Ge(1.0)])?;
    }
    Ok(())
}

fn de_option_option_u64_2<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Option<u64>>, D::Error> {
    let mut value = de::some(d)?;
    check_option_option_u64_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_8(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Min(1)])?;
    }
    Ok(())
}

fn de_option_string_8<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_8(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_9(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank, Rule::Max(64)])?;
    }
    Ok(())
}

fn de_option_string_9<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::some(d)?;
    check_option_string_9(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn default_orchestration_v2_provider_capabilities_runtime_policy()
-> OrchestrationV2RuntimePolicyCapabilities {
    OrchestrationV2RuntimePolicyCapabilities {
        enforcement: OrchestrationV2RuntimePolicyCapabilitiesEnforcement::ClientBoundary,
    }
}

fn de_null_default_orchestration_v2_runtime_policy_capabili<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<OrchestrationV2RuntimePolicyCapabilities, D::Error> {
    Ok(Option::deserialize(d)?
        .unwrap_or_else(default_orchestration_v2_provider_capabilities_runtime_policy))
}

fn check_option_i64(v: &mut Option<i64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::SafeInt])?;
    }
    Ok(())
}

fn de_option_i64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    let mut value = <Option<i64>>::deserialize(d)?;
    check_option_i64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_option_u64_2_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = de::required(d)?;
    check_option_u64_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_u64_3(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(0.0), Rule::Le(50.0)])?;
    Ok(())
}

fn de_u64_3<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_vec_orchestration_v2_search_threa(
    v: &mut Option<Vec<OrchestrationV2SearchThreadInputSkillsItem>>,
) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::max_items(x0.len(), 1000)?;
    }
    Ok(())
}

fn de_option_vec_orchestration_v2_search_threa<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<OrchestrationV2SearchThreadInputSkillsItem>>, D::Error> {
    let mut value = de::some(d)?;
    check_option_vec_orchestration_v2_search_threa(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_12(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(200)])?;
    Ok(())
}

fn de_string_12<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_12(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_option_string_5_3<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::some(d)?;
    check_option_string_5(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_option_u64_2_3<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = de::some(d)?;
    check_option_u64_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_option_i64_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    let mut value = de::some(d)?;
    check_option_i64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_13(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Max(200)])?;
    Ok(())
}

fn de_string_13<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_13(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_14(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Max(256)])?;
    Ok(())
}

fn de_string_14<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_14(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_vec_orchestration_v2_search_threa_2(
    v: &mut Option<Vec<OrchestrationV2SearchThreadResultNavigationItem>>,
) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::max_items(x0.len(), 17)?;
    }
    Ok(())
}

fn de_option_vec_orchestration_v2_search_threa_2<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<OrchestrationV2SearchThreadResultNavigationItem>>, D::Error> {
    let mut value = de::some(d)?;
    check_option_vec_orchestration_v2_search_threa_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_15(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::Min(2), Rule::Max(200)])?;
    Ok(())
}

fn de_string_15<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_15(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_u64_3(v: &mut Option<u64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::SafeInt, Rule::Ge(1.0), Rule::Le(50.0)])?;
    }
    Ok(())
}

fn de_option_u64_3_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = de::some(d)?;
    check_option_u64_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_option_string_3(v: &mut Option<Option<String>>) -> check::Checked {
    if let Some(x0) = v.as_mut()
        && let Some(x1) = x0.as_mut()
    {
        check::text(x1, &[Rule::NonBlank])?;
    }
    Ok(())
}

fn de_option_option_string_3<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Option<String>>, D::Error> {
    let mut value = de::some(d)?;
    check_option_option_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_plain_vec_orchestration_v2_thread_projection_t<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<OrchestrationV2ThreadProjectionTurnItemsItem>, D::Error> {
    Ok(<de::KnownTags<OrchestrationV2ThreadProjectionTurnItemsItem>>::deserialize(d)?.0)
}

fn de_plain_vec_orchestration_v2_projected_turn_item<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<OrchestrationV2ProjectedTurnItem>, D::Error> {
    Ok(<de::KnownRows<OrchestrationV2ProjectedTurnItem>>::deserialize(d)?.0)
}

fn de_option_string_2_3<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::some(d)?;
    check_option_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_plain_vec_orchestration_v2_thread_projection_j<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<OrchestrationV2ThreadProjectionJsonTurnItemsItem>, D::Error> {
    Ok(<de::KnownTags<OrchestrationV2ThreadProjectionJsonTurnItemsItem>>::deserialize(d)?.0)
}

fn de_plain_vec_orchestration_v2_projected_turn_item_2<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<OrchestrationV2ProjectedTurnItemJson>, D::Error> {
    Ok(<de::KnownRows<OrchestrationV2ProjectedTurnItemJson>>::deserialize(d)?.0)
}
