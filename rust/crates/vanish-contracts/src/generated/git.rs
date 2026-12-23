//! Types of `packages/contracts/src/git.ts`.

use crate::check::{self, Rule};
use crate::de;
use crate::json;
use crate::lit;
#[allow(unused_imports)]
use crate::*;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

string_enum! {
pub enum GitActionProgressKind {
ActionStarted = "action_started",
PhaseStarted = "phase_started",
HookStarted = "hook_started",
HookOutput = "hook_output",
HookFinished = "hook_finished",
ActionFinished = "action_finished",
ActionFailed = "action_failed",
}
}

string_enum! {
pub enum GitActionProgressPhase {
Branch = "branch",
Commit = "commit",
Push = "push",
Pr = "pr",
}
}

string_enum! {
pub enum GitActionProgressStream {
Stdout = "stdout",
Stderr = "stderr",
}
}

string_enum! {
pub enum GitCommandFailureReason {
AuthenticationFailed = "authentication_failed",
BranchAlreadyExists = "branch_already_exists",
BranchCheckedOutInWorktree = "branch_checked_out_in_worktree",
ConfigLocked = "config_locked",
HostKeyUnverified = "host_key_unverified",
NotARepository = "not_a_repository",
PathAlreadyExists = "path_already_exists",
PushHookFailed = "push_hook_failed",
PushRejectedByRemote = "push_rejected_by_remote",
PushRejectedNonFastForward = "push_rejected_non_fast_forward",
RefNameConflict = "ref_name_conflict",
RefNotFound = "ref_not_found",
RemoteUnreachable = "remote_unreachable",
TagWouldBeClobbered = "tag_would_be_clobbered",
}
}

string_enum! {
pub enum GitManagerFailureReason {
BranchMissing = "branch-missing",
BranchNotCheckedOut = "branch-not-checked-out",
WorktreeStale = "worktree-stale",
HeadMoved = "head-moved",
DetachedHead = "detached-head",
HeadIsBase = "head-is-base",
NotPushed = "not-pushed",
UnpushedCommits = "unpushed-commits",
PushFailed = "push-failed",
UpstreamNotRecorded = "upstream-not-recorded",
PushHooksUnreadable = "push-hooks-unreadable",
PrivateUnsupported = "private-unsupported",
BodyNotWritten = "body-not-written",
}
}

string_enum! {
pub enum GitStackedAction {
Commit = "commit",
Push = "push",
CreatePr = "create_pr",
CommitPush = "commit_push",
CommitPushPr = "commit_push_pr",
}
}

tagged_union! {
pub enum GitActionProgressEvent: "kind" {
ActionStarted(GitActionProgressEventActionStarted) = Some("action_started"),
PhaseStarted(GitActionProgressEventPhaseStarted) = Some("phase_started"),
HookStarted(GitActionProgressEventHookStarted) = Some("hook_started"),
HookOutput(GitActionProgressEventHookOutput) = Some("hook_output"),
HookFinished(GitActionProgressEventHookFinished) = Some("hook_finished"),
ActionFinished(Box<GitActionProgressEventActionFinished>) = Some("action_finished"),
ActionFailed(GitActionProgressEventActionFailed) = Some("action_failed"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitActionProgressEventActionStarted {
    #[serde(deserialize_with = "de_string")]
    pub action_id: String,
    #[serde(deserialize_with = "de_string_2")]
    pub cwd: String,
    pub action: GitStackedAction,
    pub kind: lit::ActionStarted,
    pub phases: Vec<GitActionProgressPhase>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitActionProgressEventPhaseStarted {
    #[serde(deserialize_with = "de_string")]
    pub action_id: String,
    #[serde(deserialize_with = "de_string_2")]
    pub cwd: String,
    pub action: GitStackedAction,
    pub kind: lit::PhaseStarted,
    pub phase: GitActionProgressPhase,
    #[serde(deserialize_with = "de_string")]
    pub label: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub created_branch: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitActionProgressEventHookStarted {
    #[serde(deserialize_with = "de_string")]
    pub action_id: String,
    #[serde(deserialize_with = "de_string_2")]
    pub cwd: String,
    pub action: GitStackedAction,
    pub kind: lit::HookStarted,
    #[serde(deserialize_with = "de_string")]
    pub hook_name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitActionProgressEventHookOutput {
    #[serde(deserialize_with = "de_string")]
    pub action_id: String,
    #[serde(deserialize_with = "de_string_2")]
    pub cwd: String,
    pub action: GitStackedAction,
    pub kind: lit::HookOutput,
    #[serde(deserialize_with = "de_option_string_2")]
    pub hook_name: Option<String>,
    pub stream: GitActionProgressStream,
    #[serde(deserialize_with = "de_string")]
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitActionProgressEventHookFinished {
    #[serde(deserialize_with = "de_string")]
    pub action_id: String,
    #[serde(deserialize_with = "de_string_2")]
    pub cwd: String,
    pub action: GitStackedAction,
    pub kind: lit::HookFinished,
    #[serde(deserialize_with = "de_string")]
    pub hook_name: String,
    #[serde(deserialize_with = "de_option_i64")]
    pub exit_code: Option<i64>,
    #[serde(deserialize_with = "de_option_u64")]
    pub duration_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitActionProgressEventActionFinished {
    #[serde(deserialize_with = "de_string")]
    pub action_id: String,
    #[serde(deserialize_with = "de_string_2")]
    pub cwd: String,
    pub action: GitStackedAction,
    pub kind: lit::ActionFinished,
    pub result: GitRunStackedActionResult,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitRunStackedActionResult {
    pub action: GitStackedAction,
    pub branch: GitRunStackedActionResultBranch,
    pub commit: GitRunStackedActionResultCommit,
    pub push: GitRunStackedActionResultPush,
    pub pr: GitRunStackedActionResultPr,
    pub toast: GitRunStackedActionResultToast,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitRunStackedActionResultBranch {
    pub status: GitRunStackedActionResultBranchStatus,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub name: Option<String>,
}

string_enum! {
pub enum GitRunStackedActionResultBranchStatus {
Created = "created",
SkippedNotRequested = "skipped_not_requested",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitRunStackedActionResultCommit {
    pub status: GitRunStackedActionResultCommitStatus,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2_2"
    )]
    pub commit_sha: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2_2"
    )]
    pub subject: Option<String>,
}

string_enum! {
pub enum GitRunStackedActionResultCommitStatus {
Created = "created",
SkippedNoChanges = "skipped_no_changes",
SkippedNotRequested = "skipped_not_requested",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitRunStackedActionResultPush {
    pub status: GitRunStackedActionResultPushStatus,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub branch: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub upstream_branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set_upstream: Option<bool>,
}

string_enum! {
pub enum GitRunStackedActionResultPushStatus {
Pushed = "pushed",
SkippedNotRequested = "skipped_not_requested",
SkippedUpToDate = "skipped_up_to_date",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitRunStackedActionResultPr {
    pub status: GitRunStackedActionResultPrStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub number: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub base_branch: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub head_branch: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2_2"
    )]
    pub title: Option<String>,
}

string_enum! {
pub enum GitRunStackedActionResultPrStatus {
Created = "created",
OpenedExisting = "opened_existing",
SkippedNotRequested = "skipped_not_requested",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitRunStackedActionResultToast {
    #[serde(deserialize_with = "de_string")]
    pub title: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2_2"
    )]
    pub description: Option<String>,
    pub cta: GitRunStackedActionResultToastCta,
}

tagged_union! {
pub enum GitRunStackedActionResultToastCta: "kind" {
None(GitRunStackedActionResultToastCtaNone) = Some("none"),
OpenPr(GitRunStackedActionResultToastCtaOpenPr) = Some("open_pr"),
RunAction(GitRunStackedActionResultToastCtaRunAction) = Some("run_action"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitRunStackedActionResultToastCtaNone {
    pub kind: lit::None,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitRunStackedActionResultToastCtaOpenPr {
    pub kind: lit::OpenPr,
    #[serde(deserialize_with = "de_string")]
    pub label: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitRunStackedActionResultToastCtaRunAction {
    pub kind: lit::RunAction,
    #[serde(deserialize_with = "de_string")]
    pub label: String,
    pub action: GitRunStackedActionToastRunAction,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitRunStackedActionToastRunAction {
    pub kind: GitStackedAction,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitActionProgressEventActionFailed {
    #[serde(deserialize_with = "de_string")]
    pub action_id: String,
    #[serde(deserialize_with = "de_string_2")]
    pub cwd: String,
    pub action: GitStackedAction,
    pub kind: lit::ActionFailed,
    #[serde(deserialize_with = "de::required")]
    pub phase: Option<GitActionProgressPhase>,
    #[serde(deserialize_with = "de_string")]
    pub message: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub created_branch: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitCommandError {
    #[serde(rename = "_tag")]
    pub tag: lit::GitCommandError,
    pub operation: String,
    pub command: String,
    pub cwd: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "json::numbers"
    )]
    pub argument_count: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "json::numbers"
    )]
    pub exit_code: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "json::numbers"
    )]
    pub stdout_length: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "json::numbers"
    )]
    pub stderr_length: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "json::numbers"
    )]
    pub output_length: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_lenient_option_git_command_failure_reason"
    )]
    pub reason: Option<GitCommandFailureReason>,
    pub detail: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub cause: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitManagerError {
    #[serde(rename = "_tag")]
    pub tag: lit::GitManagerError,
    pub operation: String,
    pub cwd: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_lenient_option_git_manager_failure_reason"
    )]
    pub reason: Option<GitManagerFailureReason>,
    pub detail: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub cause: Option<Value>,
}

tagged_union! {
pub enum GitManagerServiceError: "_tag" {
GitManagerError(GitManagerError) = Some("GitManagerError"),
GitPullRequestMaterializationError(GitPullRequestMaterializationError) = Some("GitPullRequestMaterializationError"),
GitCommandError(GitCommandError) = Some("GitCommandError"),
SourceControlProviderError(Box<SourceControlProviderError>) = Some("SourceControlProviderError"),
TextGenerationError(TextGenerationError) = Some("TextGenerationError"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitPullRequestMaterializationError {
    #[serde(rename = "_tag")]
    pub tag: lit::GitPullRequestMaterializationError,
    #[serde(deserialize_with = "de_string_2")]
    pub cwd: String,
    #[serde(deserialize_with = "de_u64")]
    pub pull_request_number: u64,
    #[serde(deserialize_with = "de_option_string_2")]
    pub head_repository: Option<String>,
    #[serde(deserialize_with = "de_string_3")]
    pub head_branch: String,
    #[serde(deserialize_with = "de_string_3")]
    pub local_branch: String,
    pub cause: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextGenerationError {
    #[serde(rename = "_tag")]
    pub tag: lit::TextGenerationError,
    pub operation: String,
    pub detail: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub cause: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitPreparePullRequestThreadInput {
    #[serde(deserialize_with = "de_string_2")]
    pub cwd: String,
    #[serde(deserialize_with = "de_string")]
    pub reference: String,
    pub mode: ThreadEnvMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<ThreadId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitPreparePullRequestThreadResult {
    pub pull_request: GitPreparePullRequestThreadResultPullRequest,
    #[serde(deserialize_with = "de_string_3")]
    pub branch: String,
    #[serde(deserialize_with = "de_option_string_3")]
    pub worktree_path: Option<String>,
    #[serde(default = "default_git_prepare_pull_request_thread_result_is_on_pull_request_head")]
    pub is_on_pull_request_head: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitPreparePullRequestThreadResultPullRequest {
    #[serde(deserialize_with = "de_u64")]
    pub number: u64,
    #[serde(deserialize_with = "de_string")]
    pub title: String,
    pub url: String,
    #[serde(deserialize_with = "de_string_3")]
    pub base_branch: String,
    #[serde(deserialize_with = "de_string_3")]
    pub head_branch: String,
    pub state: ChangeRequestState,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitPullRequestRefInput {
    #[serde(deserialize_with = "de_string_2")]
    pub cwd: String,
    #[serde(deserialize_with = "de_string")]
    pub reference: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitResolvePullRequestResult {
    pub pull_request: GitPreparePullRequestThreadResultPullRequest,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitRunStackedActionInput {
    #[serde(deserialize_with = "de_string")]
    pub action_id: String,
    #[serde(deserialize_with = "de_string_2")]
    pub cwd: String,
    pub action: GitStackedAction,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_4"
    )]
    pub commit_message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feature_branch: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub expected_branch: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_string"
    )]
    pub file_paths: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<ThreadId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<ProjectId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VcsBranchStatus {
    #[serde(deserialize_with = "de::required")]
    pub ref_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_repo: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VcsCreateRefInput {
    #[serde(deserialize_with = "de_string_2")]
    pub cwd: String,
    #[serde(deserialize_with = "de_string_3")]
    pub ref_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub switch_ref: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VcsCreateRefResult {
    #[serde(deserialize_with = "de_string_3")]
    pub ref_name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VcsCreateWorktreeInput {
    #[serde(deserialize_with = "de_string_2")]
    pub cwd: String,
    #[serde(deserialize_with = "de_string_3")]
    pub ref_name: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub new_ref_name: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub base_ref_name: Option<String>,
    #[serde(deserialize_with = "de_option_string_3")]
    pub path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VcsCreateWorktreeResult {
    pub worktree: VcsCreateWorktreeResultWorktree,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VcsCreateWorktreeResultWorktree {
    #[serde(deserialize_with = "de_string_2")]
    pub path: String,
    #[serde(deserialize_with = "de_string_3")]
    pub ref_name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VcsInitInput {
    #[serde(deserialize_with = "de_string_2")]
    pub cwd: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<VcsDriverKind>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VcsListRefsInput {
    #[serde(deserialize_with = "de_string_2")]
    pub cwd: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub query: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_3"
    )]
    pub cursor: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub include_matching_remote_refs: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ref_kind: Option<VcsListRefsInputRefKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_3_2"
    )]
    pub limit: Option<u64>,
}

string_enum! {
pub enum VcsListRefsInputRefKind {
All = "all",
Local = "local",
Remote = "remote",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VcsListRefsResult {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_at_repository_root: Option<bool>,
    pub refs: Vec<VcsRef>,
    pub is_repo: bool,
    pub has_primary_remote: bool,
    #[serde(deserialize_with = "de_option_u64")]
    pub next_cursor: Option<u64>,
    #[serde(deserialize_with = "de_u64_2")]
    pub total_count: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VcsRef {
    #[serde(deserialize_with = "de_string_3")]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_remote: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub remote_name: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub upstream_ref: Option<String>,
    pub current: bool,
    pub is_default: bool,
    #[serde(deserialize_with = "de_option_string_3")]
    pub worktree_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VcsPullInput {
    #[serde(deserialize_with = "de_string_2")]
    pub cwd: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VcsPullResult {
    pub status: VcsPullResultStatus,
    #[serde(deserialize_with = "de_string_3")]
    pub ref_name: String,
    #[serde(deserialize_with = "de_option_string_6")]
    pub upstream_ref: Option<String>,
}

string_enum! {
pub enum VcsPullResultStatus {
Pulled = "pulled",
SkippedUpToDate = "skipped_up_to_date",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum VcsRefreshStatusResponse {
    VcsRefreshStatusResult(Box<VcsRefreshStatusResult>),
    Omitted(VcsRefreshStatusResponseOmitted),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VcsRefreshStatusResult {
    pub is_repo: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_control_provider: Option<SourceControlProviderInfo>,
    pub has_primary_remote: bool,
    pub is_default_ref: bool,
    #[serde(deserialize_with = "de_option_string_6")]
    pub ref_name: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2_2"
    )]
    pub head_sha: Option<String>,
    pub has_working_tree_changes: bool,
    pub working_tree: VcsRefreshStatusResultWorkingTree,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch_changes: Option<VcsRefreshStatusResultBranchChanges>,
    pub has_upstream: bool,
    #[serde(deserialize_with = "de_u64_2")]
    pub ahead_count: u64,
    #[serde(deserialize_with = "de_u64_2")]
    pub behind_count: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_3"
    )]
    pub ahead_of_default_count: Option<u64>,
    #[serde(deserialize_with = "de::required")]
    pub pr: Option<VcsRefreshStatusResultPr>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_3"
    )]
    pub refs_revision: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2_2"
    )]
    pub refs_digest: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VcsRefreshStatusResultWorkingTree {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_6_2"
    )]
    pub root_path: Option<String>,
    pub files: Vec<VcsRefreshStatusResultWorkingTreeFilesItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files_omitted: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_3"
    )]
    pub file_count: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2_2"
    )]
    pub files_digest: Option<String>,
    #[serde(deserialize_with = "de_u64_2")]
    pub insertions: u64,
    #[serde(deserialize_with = "de_u64_2")]
    pub deletions: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VcsRefreshStatusResultWorkingTreeFilesItem {
    #[serde(deserialize_with = "de_string_4")]
    pub path: String,
    #[serde(deserialize_with = "de_u64_2")]
    pub insertions: u64,
    #[serde(deserialize_with = "de_u64_2")]
    pub deletions: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VcsRefreshStatusResultBranchChanges {
    #[serde(deserialize_with = "de_option_string_6")]
    pub base_ref: Option<String>,
    #[serde(deserialize_with = "de_u64_2")]
    pub insertions: u64,
    #[serde(deserialize_with = "de_u64_2")]
    pub deletions: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VcsRefreshStatusResultPr {
    #[serde(deserialize_with = "de_u64")]
    pub number: u64,
    #[serde(deserialize_with = "de_string")]
    pub title: String,
    pub url: String,
    #[serde(deserialize_with = "de_string_3")]
    pub base_ref: String,
    #[serde(deserialize_with = "de_string_3")]
    pub head_ref: String,
    pub state: ChangeRequestState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_draft: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub updated_at: Option<Option<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VcsRefreshStatusResponseOmitted {
    pub omitted: lit::True,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2_2"
    )]
    pub refs_digest: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VcsRemoveWorktreeInput {
    #[serde(deserialize_with = "de_string_2")]
    pub cwd: String,
    #[serde(deserialize_with = "de_string_2")]
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub force: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VcsStatusInput {
    #[serde(deserialize_with = "de_string_2")]
    pub cwd: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VcsStatusLocalResult {
    pub is_repo: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_control_provider: Option<SourceControlProviderInfo>,
    pub has_primary_remote: bool,
    pub is_default_ref: bool,
    #[serde(deserialize_with = "de_option_string_6")]
    pub ref_name: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2_2"
    )]
    pub head_sha: Option<String>,
    pub has_working_tree_changes: bool,
    pub working_tree: VcsRefreshStatusResultWorkingTree,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch_changes: Option<VcsRefreshStatusResultBranchChanges>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VcsStatusRemoteResult {
    pub has_upstream: bool,
    #[serde(deserialize_with = "de_u64_2")]
    pub ahead_count: u64,
    #[serde(deserialize_with = "de_u64_2")]
    pub behind_count: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_3"
    )]
    pub ahead_of_default_count: Option<u64>,
    #[serde(deserialize_with = "de::required")]
    pub pr: Option<VcsRefreshStatusResultPr>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_3"
    )]
    pub refs_revision: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VcsStatusResult {
    pub is_repo: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_control_provider: Option<SourceControlProviderInfo>,
    pub has_primary_remote: bool,
    pub is_default_ref: bool,
    #[serde(deserialize_with = "de_option_string_6")]
    pub ref_name: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2_2"
    )]
    pub head_sha: Option<String>,
    pub has_working_tree_changes: bool,
    pub working_tree: VcsRefreshStatusResultWorkingTree,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch_changes: Option<VcsRefreshStatusResultBranchChanges>,
    pub has_upstream: bool,
    #[serde(deserialize_with = "de_u64_2")]
    pub ahead_count: u64,
    #[serde(deserialize_with = "de_u64_2")]
    pub behind_count: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_3"
    )]
    pub ahead_of_default_count: Option<u64>,
    #[serde(deserialize_with = "de::required")]
    pub pr: Option<VcsRefreshStatusResultPr>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_3"
    )]
    pub refs_revision: Option<u64>,
}

tagged_union! {
pub enum VcsStatusStreamEvent: "_tag" {
Snapshot(Box<VcsStatusStreamEventSnapshot>) = Some("snapshot"),
LocalUpdated(Box<VcsStatusStreamEventLocalUpdated>) = Some("localUpdated"),
RemoteUpdated(Box<VcsStatusStreamEventRemoteUpdated>) = Some("remoteUpdated"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VcsStatusStreamEventSnapshot {
    #[serde(rename = "_tag")]
    pub tag: lit::Snapshot,
    pub local: VcsStatusLocalResult,
    #[serde(deserialize_with = "de::required")]
    pub remote: Option<VcsStatusRemoteResult>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VcsStatusStreamEventLocalUpdated {
    #[serde(rename = "_tag")]
    pub tag: lit::LocalUpdated,
    pub local: VcsStatusLocalResult,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VcsStatusStreamEventRemoteUpdated {
    #[serde(rename = "_tag")]
    pub tag: lit::RemoteUpdated,
    #[serde(deserialize_with = "de::required")]
    pub remote: Option<VcsStatusRemoteResult>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VcsStatusSubscriptionInput {
    #[serde(deserialize_with = "de_string_2")]
    pub cwd: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub include_remote: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub omit_working_tree_files: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VcsSwitchRefInput {
    #[serde(deserialize_with = "de_string_2")]
    pub cwd: String,
    #[serde(deserialize_with = "de_string_3")]
    pub ref_name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VcsSwitchRefResult {
    #[serde(deserialize_with = "de_option_string_6")]
    pub ref_name: Option<String>,
}

fn check_string(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank])?;
    Ok(())
}

fn de_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_2(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::NonBlank])?;
    Ok(())
}

fn de_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::TrimAscii, Rule::NonBlank])?;
    }
    Ok(())
}

fn de_option_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_2(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank])?;
    }
    Ok(())
}

fn de_option_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::required(d)?;
    check_option_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_i64(v: &mut Option<i64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::SafeInt])?;
    }
    Ok(())
}

fn de_option_i64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    let mut value = de::required(d)?;
    check_option_i64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_u64(v: &mut Option<u64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::SafeInt, Rule::Ge(0.0)])?;
    }
    Ok(())
}

fn de_option_u64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = de::required(d)?;
    check_option_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_option_string_2_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_u64_2(v: &mut Option<u64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::SafeInt, Rule::Ge(1.0)])?;
    }
    Ok(())
}

fn de_option_u64_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = <Option<u64>>::deserialize(d)?;
    check_option_u64_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_lenient_option_git_command_failure_reason<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<GitCommandFailureReason>, D::Error> {
    de::lenient(d, |_| Ok(()))
}

fn de_lenient_option_git_manager_failure_reason<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<GitManagerFailureReason>, D::Error> {
    de::lenient(d, |_| Ok(()))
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

fn check_string_3(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::TrimAscii, Rule::NonBlank])?;
    Ok(())
}

fn de_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_3(&mut value).map_err(D::Error::custom)?;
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

fn default_git_prepare_pull_request_thread_result_is_on_pull_request_head() -> bool {
    true
}

fn check_option_string_4(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank, Rule::Max(10000)])?;
    }
    Ok(())
}

fn de_option_string_4<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_vec_string(v: &mut Option<Vec<String>>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::min_items(x0.len(), 1)?;
        for x1 in x0.iter_mut() {
            check::text(x1, &[Rule::Min(1)])?;
        }
    }
    Ok(())
}

fn de_option_vec_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<String>>, D::Error> {
    let mut value = <Option<Vec<String>>>::deserialize(d)?;
    check_option_vec_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_5(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::TrimAscii, Rule::NonBlank, Rule::Max(4096)])?;
    }
    Ok(())
}

fn de_option_string_5<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_5(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_option_u64_3<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = <Option<u64>>::deserialize(d)?;
    check_option_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_u64_3(v: &mut Option<u64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::SafeInt, Rule::Ge(1.0), Rule::Le(200.0)])?;
    }
    Ok(())
}

fn de_option_u64_3_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = <Option<u64>>::deserialize(d)?;
    check_option_u64_3(&mut value).map_err(D::Error::custom)?;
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

fn de_option_string_6<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::required(d)?;
    check_option_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_6(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Min(1)])?;
    }
    Ok(())
}

fn de_option_string_6_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_6(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_4(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Min(1)])?;
    Ok(())
}

fn de_string_4<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}
