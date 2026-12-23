//! Types of `packages/contracts/src/pullRequest.ts`.

use crate::check::{self, Rule};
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
pub enum PullRequestAction {
Merge = "merge",
Ready = "ready",
Draft = "draft",
Close = "close",
Reopen = "reopen",
DeleteBranch = "delete-branch",
UpdateBranch = "update-branch",
EnableAutoMerge = "enable-auto-merge",
DisableAutoMerge = "disable-auto-merge",
Revert = "revert",
ApproveWorkflows = "approve-workflows",
}
}

string_enum! {
pub enum PullRequestBaseComparison {
UpToDate = "up-to-date",
Behind = "behind",
Unknown = "unknown",
}
}

string_enum! {
pub enum PullRequestCheckStatus {
Pending = "pending",
ActionRequired = "action-required",
Success = "success",
Failure = "failure",
Skipped = "skipped",
Neutral = "neutral",
Cancelled = "cancelled",
}
}

string_enum! {
pub enum PullRequestChecksState {
Passing = "passing",
Failing = "failing",
Pending = "pending",
}
}

string_enum! {
pub enum PullRequestCommentKind {
IssueComment = "issue-comment",
ReviewComment = "review-comment",
Review = "review",
}
}

string_enum! {
pub enum PullRequestDiffSide {
Left = "left",
Right = "right",
}
}

string_enum! {
pub enum PullRequestFileViewedState {
Unviewed = "unviewed",
Viewed = "viewed",
Dismissed = "dismissed",
}
}

string_enum! {
pub enum PullRequestFilterOptionKind {
Labels = "labels",
Authors = "authors",
References = "references",
}
}

string_enum! {
pub enum PullRequestInvolvement {
All = "all",
Reviewing = "reviewing",
Authored = "authored",
}
}

string_enum! {
pub enum PullRequestListState {
All = "all",
Open = "open",
Closed = "closed",
Merged = "merged",
}
}

string_enum! {
pub enum PullRequestMergeMethod {
Merge = "merge",
Squash = "squash",
Rebase = "rebase",
FastForward = "fast-forward",
}
}

string_enum! {
pub enum PullRequestMergeability {
Mergeable = "mergeable",
Conflicting = "conflicting",
Unknown = "unknown",
}
}

string_enum! {
pub enum PullRequestReactionContent {
ThumbsUp = "thumbs-up",
ThumbsDown = "thumbs-down",
Laugh = "laugh",
Hooray = "hooray",
Confused = "confused",
Heart = "heart",
Rocket = "rocket",
Eyes = "eyes",
}
}

string_enum! {
pub enum PullRequestReferenceSigil {
Empty = "#",
Empty2 = "!",
}
}

string_enum! {
pub enum PullRequestRefreshReason {
Turn = "turn",
TurnPushed = "turn-pushed",
Mutation = "mutation",
ChecksRerun = "checks-rerun",
Invalidate = "invalidate",
}
}

string_enum! {
pub enum PullRequestReviewDecision {
Approved = "approved",
ChangesRequested = "changes-requested",
ReviewRequired = "review-required",
}
}

string_enum! {
pub enum PullRequestReviewVerdict {
Comment = "comment",
Approve = "approve",
RequestChanges = "request-changes",
}
}

string_enum! {
pub enum PullRequestReviewerKind {
User = "user",
Team = "team",
}
}

string_enum! {
pub enum PullRequestState {
Open = "open",
Closed = "closed",
Merged = "merged",
}
}

string_enum! {
pub enum PullRequestUnavailableReason {
CliMissing = "cli-missing",
CliUnauthenticated = "cli-unauthenticated",
ProviderUnsupported = "provider-unsupported",
RepositoryWithoutProject = "repository-without-project",
}
}

string_enum! {
pub enum PullRequestUpdateMethod {
Merge = "merge",
Rebase = "rebase",
}
}

string_enum! {
pub enum PullRequestViewedFilesStore {
Host = "host",
Environment = "environment",
}
}

string_enum! {
pub enum PullRequestVisibility {
Public = "public",
Private = "private",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestActionInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub stack_number: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_stack_heads: Option<Vec<PullRequestStackHead>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub expected_head_sha: Option<String>,
    pub project_id: ProjectId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub host: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub expected_account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_stale: Option<bool>,
    #[serde(deserialize_with = "de_string")]
    pub repository: String,
    #[serde(deserialize_with = "de_u64")]
    pub number: u64,
    pub action: PullRequestAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_method: Option<PullRequestMergeMethod>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_method: Option<PullRequestUpdateMethod>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_with_summary: Option<lit::True>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestStackHead {
    #[serde(deserialize_with = "de_u64")]
    pub number: u64,
    #[serde(deserialize_with = "de_string")]
    pub head_sha: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestActivity {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub author: Option<Option<PullRequestActor>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewers: Option<Vec<PullRequestActor>>,
    pub comments: Vec<PullRequestComment>,
    #[serde(deserialize_with = "de_u64_2")]
    pub comment_count: u64,
    pub comments_truncated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_threads_truncated: Option<bool>,
    pub review_threads: Vec<PullRequestReviewThread>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overview_threads: Option<Vec<PullRequestOverviewThread>>,
    pub commits: Vec<PullRequestCommit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reactions: Option<Vec<PullRequestReaction>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestActor {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_bot: Option<bool>,
    #[serde(deserialize_with = "de_string")]
    pub login: String,
    #[serde(deserialize_with = "de::required")]
    pub name: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub avatar_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestComment {
    #[serde(deserialize_with = "de_string")]
    pub id: String,
    pub kind: PullRequestCommentKind,
    #[serde(deserialize_with = "de::required")]
    pub author: Option<PullRequestActor>,
    pub body: String,
    pub created_at: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub edited_at: Option<Option<String>>,
    #[serde(deserialize_with = "de::required")]
    pub url: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub path: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub review_state: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reactions: Option<Vec<PullRequestReaction>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub can_edit: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestReaction {
    pub content: PullRequestReactionContent,
    #[serde(deserialize_with = "de_u64")]
    pub count: u64,
    #[serde(deserialize_with = "de_vec_string")]
    pub actors: Vec<String>,
    pub viewer_has_reacted: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestReviewThread {
    #[serde(deserialize_with = "de_string")]
    pub id: String,
    #[serde(deserialize_with = "de_string_2")]
    pub path: String,
    #[serde(deserialize_with = "de_option_u64_2")]
    pub line: Option<u64>,
    pub side: PullRequestDiffSide,
    pub is_resolved: bool,
    pub is_outdated: bool,
    pub comments: Vec<PullRequestThreadComment>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2_2"
    )]
    pub comment_count: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub next_comments_cursor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub can_resolve: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestThreadComment {
    #[serde(deserialize_with = "de_string")]
    pub id: String,
    #[serde(deserialize_with = "de::required")]
    pub author: Option<PullRequestActor>,
    pub body: String,
    pub created_at: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub edited_at: Option<Option<String>>,
    #[serde(deserialize_with = "de::required")]
    pub url: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub review_url: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reactions: Option<Vec<PullRequestReaction>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub can_edit: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestOverviewThread {
    #[serde(deserialize_with = "de_string")]
    pub id: String,
    pub path: (),
    pub line: (),
    pub side: PullRequestDiffSide,
    pub is_resolved: bool,
    pub is_outdated: bool,
    pub comments: Vec<PullRequestThreadComment>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2_2"
    )]
    pub comment_count: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub next_comments_cursor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub can_resolve: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestCommit {
    #[serde(deserialize_with = "de_string")]
    pub oid: String,
    pub message_headline: String,
    pub committed_date: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2_2"
    )]
    pub additions: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2_2"
    )]
    pub deletions: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2_2"
    )]
    pub changed_files: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authors: Option<Vec<PullRequestActor>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestArtifacts {
    pub items: Vec<PullRequestArtifactsItemsItem>,
    pub has_next_page: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub html: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestArtifactsItemsItem {
    #[serde(deserialize_with = "de_u64")]
    pub number: u64,
    pub name: String,
    #[serde(deserialize_with = "de::required")]
    pub author: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub commit_sha: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub markdown: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub html_updated_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestArtifactsInput {
    pub project_id: ProjectId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub host: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub expected_account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_stale: Option<bool>,
    #[serde(deserialize_with = "de_string")]
    pub repository: String,
    #[serde(deserialize_with = "de_u64")]
    pub number: u64,
    #[serde(deserialize_with = "de_u64")]
    pub page: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub head_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub html: Option<PullRequestArtifactsInputHtml>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestArtifactsInputHtml {
    #[serde(deserialize_with = "de_u64")]
    pub number: u64,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestCapabilities {
    pub diff: bool,
    pub comment: bool,
    #[serde(deserialize_with = "de_plain_vec_pull_request_action")]
    pub actions: Vec<PullRequestAction>,
    #[serde(deserialize_with = "de_plain_vec_pull_request_merge_method")]
    pub merge_methods: Vec<PullRequestMergeMethod>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delete_branch: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_plain_opt_option_vec_pull_request_update_method"
    )]
    pub update_methods: Option<Vec<PullRequestUpdateMethod>>,
    pub search: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reactions: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewed_files: Option<PullRequestViewedFilesStore>,
    pub review: PullRequestReviewCapabilities,
    pub reviewers: PullRequestReviewerCapabilities,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit: Option<PullRequestEditCapabilities>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifacts: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stacks: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack_actions: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack_auto_merge: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub labels: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mentions: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_plain_opt_option_vec_pull_request_reference_sigil"
    )]
    pub reference_sigils: Option<Vec<PullRequestReferenceSigil>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks_always_report: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub withheld_file_diff: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestReviewCapabilities {
    pub inline_comment: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range_comment: Option<bool>,
    pub reply: bool,
    pub resolve: bool,
    #[serde(deserialize_with = "de_plain_vec_pull_request_review_verdict")]
    pub verdicts: Vec<PullRequestReviewVerdict>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestReviewerCapabilities {
    pub request: bool,
    pub list_candidates: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search_candidates: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestEditCapabilities {
    pub change_request: bool,
    pub comment: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maintainer_edits: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestChangeBreakdown {
    pub code: PullRequestChangeBreakdownCode,
    pub tests: PullRequestChangeBreakdownCode,
    pub mocks: PullRequestChangeBreakdownCode,
    pub generated: PullRequestChangeBreakdownCode,
    #[serde(
        default = "default_pull_request_change_breakdown_docs",
        deserialize_with = "de_null_default_pull_request_change_breakdown_code"
    )]
    pub docs: PullRequestChangeBreakdownCode,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestChangeBreakdownCode {
    #[serde(deserialize_with = "de_u64_2")]
    pub additions: u64,
    #[serde(deserialize_with = "de_u64_2")]
    pub deletions: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestCheck {
    #[serde(deserialize_with = "de_string")]
    pub name: String,
    pub status: PullRequestCheckStatus,
    #[serde(deserialize_with = "de::required")]
    pub description: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestChecks {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "json::numbers"
    )]
    pub observed_at: Option<f64>,
    pub state: PullRequestState,
    pub checks: Vec<PullRequestCheck>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2_2"
    )]
    pub workflow_approvals_required: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestCommentInput {
    pub project_id: ProjectId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub host: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub expected_account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_stale: Option<bool>,
    #[serde(deserialize_with = "de_string")]
    pub repository: String,
    #[serde(deserialize_with = "de_u64")]
    pub number: u64,
    #[serde(deserialize_with = "de_string_3")]
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestCommentUpdateInput {
    pub project_id: ProjectId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub host: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub expected_account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_stale: Option<bool>,
    #[serde(deserialize_with = "de_string")]
    pub repository: String,
    #[serde(deserialize_with = "de_u64")]
    pub number: u64,
    #[serde(deserialize_with = "de_string")]
    pub comment_id: String,
    pub kind: PullRequestCommentUpdateInputKind,
    #[serde(deserialize_with = "de_string_3")]
    pub body: String,
}

string_enum! {
pub enum PullRequestCommentUpdateInputKind {
IssueComment = "issue-comment",
ReviewComment = "review-comment",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestDetail {
    pub provider: SourceControlProviderKind,
    pub capabilities: PullRequestCapabilities,
    pub viewer_permissions: PullRequestViewerPermissions,
    pub project_id: ProjectId,
    #[serde(deserialize_with = "de_string")]
    pub project_title: String,
    #[serde(deserialize_with = "de_string")]
    pub workspace_root: String,
    #[serde(deserialize_with = "de_string")]
    pub repository: String,
    #[serde(deserialize_with = "de_u64")]
    pub number: u64,
    #[serde(deserialize_with = "de_string")]
    pub title: String,
    pub body: String,
    #[serde(deserialize_with = "de_string")]
    pub url: String,
    #[serde(deserialize_with = "de::required")]
    pub author: Option<PullRequestActor>,
    pub state: PullRequestState,
    pub is_draft: bool,
    pub mergeability: PullRequestMergeability,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rebase_required: Option<bool>,
    #[serde(deserialize_with = "de_u64_2")]
    pub additions: u64,
    #[serde(deserialize_with = "de_u64_2")]
    pub deletions: u64,
    #[serde(deserialize_with = "de_u64_2")]
    pub changed_files: u64,
    #[serde(deserialize_with = "de_string_4")]
    pub head_branch: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_string"
    )]
    pub head_repository_name_with_owner: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub head_sha: Option<String>,
    #[serde(deserialize_with = "de_string_4")]
    pub base_branch: String,
    pub created_at: String,
    pub updated_at: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "json::numbers"
    )]
    pub observed_at: Option<f64>,
    #[serde(deserialize_with = "de::required")]
    pub merged_at: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub merge_commit_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merged_by: Option<PullRequestActor>,
    #[serde(deserialize_with = "de::required")]
    pub closed_at: Option<String>,
    pub reviewers: Vec<PullRequestActor>,
    pub labels: Vec<PullRequestLabel>,
    pub checks: Vec<PullRequestCheck>,
    pub merge_capabilities: PullRequestMergeCapabilities,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub viewer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_comparison: Option<PullRequestBaseComparison>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2_2"
    )]
    pub behind_by: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_merge_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_merge_method: Option<PullRequestMergeMethod>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_queue: Option<PullRequestMergeQueueEntry>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2_2"
    )]
    pub workflow_approvals_required: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub review_decision: Option<Option<PullRequestReviewDecision>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_queue_removal: Option<PullRequestMergeQueueRemoval>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maintainer_can_modify: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visibility: Option<PullRequestVisibility>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestViewerPermissions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack_rebase: Option<bool>,
    #[serde(deserialize_with = "de_plain_vec_pull_request_action")]
    pub actions: Vec<PullRequestAction>,
    pub comment: bool,
    pub resolve: bool,
    #[serde(deserialize_with = "de_plain_vec_pull_request_review_verdict")]
    pub verdicts: Vec<PullRequestReviewVerdict>,
    pub request_reviewers: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_plain_opt_option_vec_pull_request_update_method"
    )]
    pub update_methods: Option<Vec<PullRequestUpdateMethod>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub labels: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit_change_request: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maintainer_edits: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_advisory: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestLabel {
    #[serde(deserialize_with = "de_string")]
    pub name: String,
    #[serde(deserialize_with = "de::required")]
    pub color: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub description: Option<Option<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestMergeCapabilities {
    pub merge: bool,
    pub squash: bool,
    pub rebase: bool,
    #[serde(
        rename = "fast-forward",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub fast_forward: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestMergeQueueEntry {
    pub state: PullRequestMergeQueueEntryState,
    #[serde(deserialize_with = "de_u64_2")]
    pub position: u64,
}

string_enum! {
pub enum PullRequestMergeQueueEntryState {
Queued = "queued",
AwaitingChecks = "awaiting-checks",
Mergeable = "mergeable",
Unmergeable = "unmergeable",
Locked = "locked",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestMergeQueueRemoval {
    #[serde(deserialize_with = "de_string")]
    pub id: String,
    pub removed_at: String,
    #[serde(deserialize_with = "de::required")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestDetailView {
    pub provider: SourceControlProviderKind,
    pub capabilities: PullRequestCapabilities,
    pub viewer_permissions: PullRequestViewerPermissions,
    pub project_id: ProjectId,
    #[serde(deserialize_with = "de_string")]
    pub project_title: String,
    #[serde(deserialize_with = "de_string")]
    pub workspace_root: String,
    #[serde(deserialize_with = "de_string")]
    pub repository: String,
    #[serde(deserialize_with = "de_u64")]
    pub number: u64,
    #[serde(deserialize_with = "de_string")]
    pub title: String,
    pub body: String,
    #[serde(deserialize_with = "de_string")]
    pub url: String,
    #[serde(deserialize_with = "de::required")]
    pub author: Option<PullRequestActor>,
    pub state: PullRequestState,
    pub is_draft: bool,
    pub mergeability: PullRequestMergeability,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rebase_required: Option<bool>,
    #[serde(deserialize_with = "de_u64_2")]
    pub additions: u64,
    #[serde(deserialize_with = "de_u64_2")]
    pub deletions: u64,
    #[serde(deserialize_with = "de_u64_2")]
    pub changed_files: u64,
    #[serde(deserialize_with = "de_string_4")]
    pub head_branch: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_string"
    )]
    pub head_repository_name_with_owner: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub head_sha: Option<String>,
    #[serde(deserialize_with = "de_string_4")]
    pub base_branch: String,
    pub created_at: String,
    pub updated_at: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "json::numbers"
    )]
    pub observed_at: Option<f64>,
    #[serde(deserialize_with = "de::required")]
    pub merged_at: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub merge_commit_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merged_by: Option<PullRequestActor>,
    #[serde(deserialize_with = "de::required")]
    pub closed_at: Option<String>,
    pub reviewers: Vec<PullRequestActor>,
    pub labels: Vec<PullRequestLabel>,
    pub checks: Vec<PullRequestCheck>,
    pub merge_capabilities: PullRequestMergeCapabilities,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub viewer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_comparison: Option<PullRequestBaseComparison>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2_2"
    )]
    pub behind_by: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_merge_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_merge_method: Option<PullRequestMergeMethod>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_queue: Option<PullRequestMergeQueueEntry>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2_2"
    )]
    pub workflow_approvals_required: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub review_decision: Option<Option<PullRequestReviewDecision>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_queue_removal: Option<PullRequestMergeQueueRemoval>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maintainer_can_modify: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visibility: Option<PullRequestVisibility>,
    pub comments: Vec<PullRequestComment>,
    #[serde(deserialize_with = "de_u64_2")]
    pub comment_count: u64,
    pub comments_truncated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_threads_truncated: Option<bool>,
    pub review_threads: Vec<PullRequestReviewThread>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overview_threads: Option<Vec<PullRequestOverviewThread>>,
    pub commits: Vec<PullRequestCommit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reactions: Option<Vec<PullRequestReaction>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestDiffFileContentsInput {
    pub project_id: ProjectId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub host: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub expected_account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_stale: Option<bool>,
    #[serde(deserialize_with = "de_string")]
    pub repository: String,
    #[serde(deserialize_with = "de_u64")]
    pub number: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub commit: Option<String>,
    pub change_type: ReviewDiffChangeType,
    #[serde(deserialize_with = "de_string_2")]
    pub old_path: String,
    #[serde(deserialize_with = "de_string_2")]
    pub new_path: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestDiffFileContentsResult {
    pub old_contents: String,
    pub new_contents: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestDiffInput {
    pub project_id: ProjectId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub host: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub expected_account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_stale: Option<bool>,
    #[serde(deserialize_with = "de_string")]
    pub repository: String,
    #[serde(deserialize_with = "de_u64")]
    pub number: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub cursor: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub commit: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestDiffResult {
    pub patch: String,
    pub truncated: bool,
    #[serde(deserialize_with = "de_option_string_3")]
    pub next_cursor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub omitted_file_stats: Option<Vec<PullRequestOmittedFileStat>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub withheld_files_readable: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestOmittedFileStat {
    #[serde(deserialize_with = "de_string_2")]
    pub path: String,
    #[serde(serialize_with = "json::numbers")]
    pub additions: f64,
    #[serde(serialize_with = "json::numbers")]
    pub deletions: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestDiffStat {
    pub project_id: ProjectId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub host: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub repository: String,
    #[serde(deserialize_with = "de_u64")]
    pub number: u64,
    #[serde(deserialize_with = "de_u64_2")]
    pub additions: u64,
    #[serde(deserialize_with = "de_u64_2")]
    pub deletions: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestFileViewed {
    #[serde(deserialize_with = "de_string_5")]
    pub path: String,
    pub state: PullRequestFileViewedState,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestFilesViewedResult {
    pub files: Vec<PullRequestFileViewed>,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestFilterOptions {
    pub labels: Vec<PullRequestLabel>,
    pub authors: Vec<PullRequestActor>,
    #[serde(
        default,
        deserialize_with = "de_null_default_vec_pull_request_reference_candidate"
    )]
    pub references: Vec<PullRequestReferenceCandidate>,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestReferenceCandidate {
    #[serde(deserialize_with = "de_string")]
    pub reference: String,
    pub kind: PullRequestReferenceCandidateKind,
    #[serde(deserialize_with = "de_u64")]
    pub number: u64,
    pub title: String,
    pub state: ChangeRequestState,
}

string_enum! {
pub enum PullRequestReferenceCandidateKind {
Issue = "issue",
ChangeRequest = "change-request",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestFilterOptionsInput {
    pub kind: PullRequestFilterOptionKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<ProjectId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_project_id"
    )]
    pub project_ids: Option<Vec<ProjectId>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub host: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_3_2"
    )]
    pub query: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sigil: Option<PullRequestReferenceSigil>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestInvalidateInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<PullRequestRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files_viewed_only: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestRef {
    pub project_id: ProjectId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub host: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub expected_account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_stale: Option<bool>,
    #[serde(deserialize_with = "de_string")]
    pub repository: String,
    #[serde(deserialize_with = "de_u64")]
    pub number: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestLabelCandidate {
    #[serde(deserialize_with = "de_string")]
    pub name: String,
    #[serde(deserialize_with = "de::required")]
    pub color: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub description: Option<String>,
    pub is_applied: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestLabelCandidateList {
    pub candidates: Vec<PullRequestLabelCandidate>,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestLabelChangeInput {
    pub project_id: ProjectId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub host: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub expected_account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_stale: Option<bool>,
    #[serde(deserialize_with = "de_string")]
    pub repository: String,
    #[serde(deserialize_with = "de_u64")]
    pub number: u64,
    #[serde(deserialize_with = "de_vec_string_2")]
    pub labels: Vec<String>,
    pub applied: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestLinkedThreadsResult {
    pub threads: Vec<PullRequestLinkedThreadsResultThreadsItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestLinkedThreadsResultThreadsItem {
    pub id: ThreadId,
    pub project_id: ProjectId,
    pub title: String,
    #[serde(deserialize_with = "de::required")]
    pub archived_at: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub settled: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestListEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack: Option<PullRequestStackMembership>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub viewer: Option<String>,
    pub provider: SourceControlProviderKind,
    #[serde(deserialize_with = "de_string")]
    pub host: String,
    pub project_id: ProjectId,
    #[serde(deserialize_with = "de_string")]
    pub project_title: String,
    #[serde(deserialize_with = "de_string")]
    pub repository: String,
    #[serde(deserialize_with = "de_u64")]
    pub number: u64,
    #[serde(deserialize_with = "de_string")]
    pub title: String,
    #[serde(deserialize_with = "de_string")]
    pub url: String,
    #[serde(deserialize_with = "de::required")]
    pub author: Option<PullRequestActor>,
    #[serde(deserialize_with = "de_string_4")]
    pub head_branch: String,
    #[serde(deserialize_with = "de_string_4")]
    pub base_branch: String,
    pub state: PullRequestState,
    pub is_draft: bool,
    pub mergeability: PullRequestMergeability,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rebase_required: Option<bool>,
    #[serde(deserialize_with = "de_u64_2")]
    pub additions: u64,
    #[serde(deserialize_with = "de_u64_2")]
    pub deletions: u64,
    pub created_at: String,
    pub updated_at: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "json::numbers"
    )]
    pub observed_at: Option<f64>,
    pub viewer_review_requested: bool,
    pub labels: Vec<PullRequestLabel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_decision: Option<PullRequestReviewDecision>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks_state: Option<PullRequestChecksState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visibility: Option<PullRequestVisibility>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestStackMembership {
    #[serde(deserialize_with = "de_u64")]
    pub number: u64,
    #[serde(deserialize_with = "de_u64")]
    pub position: u64,
    #[serde(deserialize_with = "de_u64")]
    pub size: u64,
    #[serde(deserialize_with = "de_string_4")]
    pub base: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestListFilters {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<PullRequestListFiltersDraft>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<PullRequestListFiltersReview>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks: Option<PullRequestListFiltersChecks>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_vec_string"
    )]
    pub labels: Option<Vec<Vec<String>>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_string"
    )]
    pub excluded_labels: Option<Vec<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_4"
    )]
    pub author: Option<String>,
}

string_enum! {
pub enum PullRequestListFiltersDraft {
Only = "only",
Hide = "hide",
}
}

string_enum! {
pub enum PullRequestListFiltersReview {
Approved = "approved",
ChangesRequested = "changes-requested",
ReviewRequired = "review-required",
None = "none",
}
}

string_enum! {
pub enum PullRequestListFiltersChecks {
Passing = "passing",
Failing = "failing",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestListInput {
    pub state: PullRequestListState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub involvement: Option<PullRequestInvolvement>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filters: Option<PullRequestListFilters>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<ProjectId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_project_id"
    )]
    pub project_ids: Option<Vec<ProjectId>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub host: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_3"
    )]
    pub limit: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_index_map_string_string"
    )]
    pub cursors: Option<IndexMap<String, String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_4"
    )]
    pub query: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestListProjectError {
    pub project_id: ProjectId,
    #[serde(deserialize_with = "de_string")]
    pub project_title: String,
    #[serde(deserialize_with = "de_string")]
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<SourceControlFailureReason>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestListResult {
    #[serde(deserialize_with = "de_index_map_string_string")]
    pub viewers: IndexMap<String, String>,
    pub providers: Vec<PullRequestProviderSummary>,
    pub entries: Vec<PullRequestListEntry>,
    pub errors: Vec<PullRequestListProjectError>,
    pub truncated: bool,
    #[serde(deserialize_with = "de_index_map_string_string_2")]
    pub next_cursors: IndexMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestProviderSummary {
    #[serde(deserialize_with = "de_string")]
    pub host: String,
    pub kind: SourceControlProviderKind,
    pub searches_on_host: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_plain_opt_option_vec_pull_request_action"
    )]
    pub actions: Option<Vec<PullRequestAction>>,
    #[serde(deserialize_with = "de_u64")]
    pub project_count: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_ids: Option<Vec<ProjectId>>,
    pub configured: bool,
    #[serde(deserialize_with = "de_option_string_3")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestListStatsInput {
    #[serde(deserialize_with = "de_vec_pull_request_ref")]
    pub refs: Vec<PullRequestRef>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestListStatsResult {
    pub stats: Vec<PullRequestDiffStat>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestOperationError {
    #[serde(rename = "_tag")]
    pub tag: lit::PullRequestOperationError,
    pub operation: String,
    #[serde(deserialize_with = "de_string")]
    pub detail: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<lit::NotFound2>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list_result: Option<PullRequestListResult>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub cause: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestPreview {
    pub project_id: ProjectId,
    #[serde(deserialize_with = "de_string")]
    pub repository: String,
    #[serde(deserialize_with = "de_u64")]
    pub number: u64,
    #[serde(deserialize_with = "de_string")]
    pub title: String,
    #[serde(deserialize_with = "de_string")]
    pub url: String,
    #[serde(deserialize_with = "de::required")]
    pub author: Option<PullRequestActor>,
    pub state: PullRequestState,
    pub is_draft: bool,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "json::numbers"
    )]
    pub observed_at: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestReactionInput {
    pub project_id: ProjectId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub host: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub expected_account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_stale: Option<bool>,
    #[serde(deserialize_with = "de_string")]
    pub repository: String,
    #[serde(deserialize_with = "de_u64")]
    pub number: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub subject_id: Option<String>,
    pub content: PullRequestReactionContent,
    pub reacted: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestRefreshEvent {
    #[serde(deserialize_with = "de_u64_2")]
    pub revision: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub stream_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<PullRequestRefreshScope>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<PullRequestRefreshReason>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestRefreshScope {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<ProjectId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_ids: Option<Vec<ProjectId>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repositories: Option<Vec<PullRequestRefreshRepository>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<PullRequestRef>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestRefreshRepository {
    #[serde(deserialize_with = "de_string")]
    pub host: String,
    #[serde(deserialize_with = "de_string")]
    pub repository: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PullRequestRefreshSignal {
    #[serde(deserialize_with = "de_u64_2")]
    Number(u64),
    PullRequestRefreshEvent(Box<PullRequestRefreshEvent>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestReportStateInput {
    pub reference: PullRequestRef,
    pub state: PullRequestState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_draft: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestReviewCommentDraft {
    #[serde(deserialize_with = "de_string")]
    pub path: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub old_path: Option<String>,
    pub position: PullRequestReviewPosition,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_position: Option<PullRequestReviewPosition>,
    #[serde(deserialize_with = "de_string_3")]
    pub body: String,
}

tagged_union! {
pub enum PullRequestReviewPosition: "kind" {
Added(PullRequestReviewPositionAdded) = Some("added"),
Deleted(PullRequestReviewPositionDeleted) = Some("deleted"),
Context(PullRequestReviewPositionContext) = Some("context"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestReviewPositionAdded {
    pub kind: lit::Added,
    #[serde(deserialize_with = "de_u64")]
    pub new_line: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestReviewPositionDeleted {
    pub kind: lit::Deleted,
    #[serde(deserialize_with = "de_u64")]
    pub old_line: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestReviewPositionContext {
    pub kind: lit::Context,
    #[serde(deserialize_with = "de_u64")]
    pub old_line: u64,
    #[serde(deserialize_with = "de_u64")]
    pub new_line: u64,
    pub side: PullRequestDiffSide,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestReviewerCandidate {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_bot: Option<bool>,
    #[serde(deserialize_with = "de_string")]
    pub login: String,
    #[serde(deserialize_with = "de::required")]
    pub name: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub avatar_url: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub id: String,
    pub kind: PullRequestReviewerKind,
    pub is_requested: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestReviewerCandidateList {
    pub candidates: Vec<PullRequestReviewerCandidate>,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestReviewerCandidatesInput {
    pub project_id: ProjectId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub host: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub expected_account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_stale: Option<bool>,
    #[serde(deserialize_with = "de_string")]
    pub repository: String,
    #[serde(deserialize_with = "de_u64")]
    pub number: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_3_2"
    )]
    pub query: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestReviewerRequestInput {
    pub project_id: ProjectId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub host: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub expected_account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_stale: Option<bool>,
    #[serde(deserialize_with = "de_string")]
    pub repository: String,
    #[serde(deserialize_with = "de_u64")]
    pub number: u64,
    #[serde(deserialize_with = "de_vec_pull_request_reviewer_request_input_")]
    pub reviewers: Vec<PullRequestReviewerRequestInputReviewersItem>,
    pub requested: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestReviewerRequestInputReviewersItem {
    #[serde(deserialize_with = "de_string")]
    pub id: String,
    pub kind: PullRequestReviewerKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestRoutingIdentityInput {
    #[serde(deserialize_with = "de_string")]
    pub host: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub repository: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestRoutingIdentityResult {
    #[serde(deserialize_with = "de_string")]
    pub account_id: String,
    #[serde(deserialize_with = "de_string")]
    pub host: String,
    pub provider: SourceControlProviderKind,
    #[serde(deserialize_with = "de_string")]
    pub viewer: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestRoutingResult {
    #[serde(deserialize_with = "de_string")]
    pub account_id: String,
    #[serde(deserialize_with = "de_string")]
    pub host: String,
    pub provider: SourceControlProviderKind,
    #[serde(deserialize_with = "de_string")]
    pub viewer: String,
    #[serde(deserialize_with = "de_string")]
    pub project_title: String,
    #[serde(deserialize_with = "de_string")]
    pub workspace_root: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestSetFilesViewedInput {
    pub project_id: ProjectId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub host: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub expected_account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_stale: Option<bool>,
    #[serde(deserialize_with = "de_string")]
    pub repository: String,
    #[serde(deserialize_with = "de_u64")]
    pub number: u64,
    #[serde(deserialize_with = "de_vec_pull_request_set_files_viewed_input_")]
    pub files: Vec<PullRequestSetFilesViewedInputFilesItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestSetFilesViewedInputFilesItem {
    #[serde(deserialize_with = "de_string_5")]
    pub path: String,
    pub viewed: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub revision: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestStack {
    #[serde(deserialize_with = "de_string")]
    pub id: String,
    #[serde(deserialize_with = "de_u64")]
    pub number: u64,
    #[serde(deserialize_with = "de_string")]
    pub url: String,
    #[serde(deserialize_with = "de_string_4")]
    pub base: String,
    pub layers: Vec<PullRequestStackLayersItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestStackLayersItem {
    #[serde(deserialize_with = "de_u64")]
    pub number: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_draft: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub head_sha: Option<String>,
    #[serde(deserialize_with = "de_string_4")]
    pub head_branch: String,
    pub state: PullRequestState,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestSubmitReviewInput {
    pub project_id: ProjectId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub host: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub expected_account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_stale: Option<bool>,
    #[serde(deserialize_with = "de_string")]
    pub repository: String,
    #[serde(deserialize_with = "de_u64")]
    pub number: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub expected_head_sha: Option<String>,
    pub verdict: PullRequestReviewVerdict,
    #[serde(deserialize_with = "de_string_6")]
    pub body: String,
    pub comments: Vec<PullRequestReviewCommentDraft>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestSubscribeRefreshesInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scoped: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestSummary {
    pub provider: SourceControlProviderKind,
    pub project_id: ProjectId,
    #[serde(deserialize_with = "de_string")]
    pub repository: String,
    #[serde(deserialize_with = "de_u64")]
    pub number: u64,
    #[serde(deserialize_with = "de_string")]
    pub title: String,
    #[serde(deserialize_with = "de_string")]
    pub url: String,
    pub state: PullRequestState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_draft: Option<bool>,
    #[serde(deserialize_with = "de_string_4")]
    pub head_branch: String,
    #[serde(deserialize_with = "de_string_4")]
    pub base_branch: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub closed_at: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub merged_at: Option<Option<String>>,
    pub updated_at: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "json::numbers"
    )]
    pub observed_at: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub author: Option<Option<PullRequestActor>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2_2"
    )]
    pub additions: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2_2"
    )]
    pub deletions: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2_2"
    )]
    pub changed_files: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub review_decision: Option<Option<PullRequestReviewDecision>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub checks_state: Option<Option<PullRequestChecksState>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mergeability: Option<PullRequestMergeability>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rebase_required: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub stack: Option<Option<PullRequestStackMembership>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub head_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_merge_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_merge_method: Option<PullRequestMergeMethod>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_queue: Option<PullRequestMergeQueueEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestThreadCommentsInput {
    pub project_id: ProjectId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub host: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub expected_account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_stale: Option<bool>,
    #[serde(deserialize_with = "de_string")]
    pub repository: String,
    #[serde(deserialize_with = "de_u64")]
    pub number: u64,
    #[serde(deserialize_with = "de_string")]
    pub thread_id: String,
    #[serde(deserialize_with = "de_string")]
    pub cursor: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestThreadCommentsResult {
    pub comments: Vec<PullRequestThreadComment>,
    #[serde(deserialize_with = "de_option_string_3")]
    pub next_cursor: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2_2"
    )]
    pub hidden_count: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestThreadReplyInput {
    pub project_id: ProjectId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub host: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub expected_account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_stale: Option<bool>,
    #[serde(deserialize_with = "de_string")]
    pub repository: String,
    #[serde(deserialize_with = "de_u64")]
    pub number: u64,
    #[serde(deserialize_with = "de_string")]
    pub thread_id: String,
    #[serde(deserialize_with = "de_string_3")]
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestThreadResolutionInput {
    pub project_id: ProjectId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub host: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub expected_account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_stale: Option<bool>,
    #[serde(deserialize_with = "de_string")]
    pub repository: String,
    #[serde(deserialize_with = "de_u64")]
    pub number: u64,
    #[serde(deserialize_with = "de_string")]
    pub thread_id: String,
    pub resolved: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestUnavailableError {
    #[serde(rename = "_tag")]
    pub tag: lit::PullRequestUnavailableError,
    pub reason: PullRequestUnavailableReason,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<SourceControlProviderKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list_result: Option<PullRequestListResult>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub requirement: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub repository: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub host: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub cause: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestUpdateInput {
    pub project_id: ProjectId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub host: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub expected_account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_stale: Option<bool>,
    #[serde(deserialize_with = "de_string")]
    pub repository: String,
    #[serde(deserialize_with = "de_u64")]
    pub number: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_6"
    )]
    pub title: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_7"
    )]
    pub body: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maintainer_can_modify: Option<bool>,
}

pub type PullRequestListCursors = IndexMap<String, String>;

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

fn check_option_string(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank])?;
    }
    Ok(())
}

fn de_option_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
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

fn check_u64(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(1.0)])?;
    Ok(())
}

fn de_u64<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64(&mut value).map_err(D::Error::custom)?;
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

fn check_string_2(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Min(1)])?;
    Ok(())
}

fn de_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_option_u64_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = de::required(d)?;
    check_option_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_u64_2(v: &mut Option<u64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::SafeInt, Rule::Ge(0.0)])?;
    }
    Ok(())
}

fn de_option_u64_2_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = <Option<u64>>::deserialize(d)?;
    check_option_u64_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_plain_vec_pull_request_action<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<PullRequestAction>, D::Error> {
    Ok(<de::Readable<PullRequestAction>>::deserialize(d)?.0)
}

fn de_plain_vec_pull_request_merge_method<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<PullRequestMergeMethod>, D::Error> {
    Ok(<de::Readable<PullRequestMergeMethod>>::deserialize(d)?.0)
}

fn de_plain_opt_option_vec_pull_request_update_method<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<PullRequestUpdateMethod>>, D::Error> {
    Ok(<Option<de::Readable<PullRequestUpdateMethod>>>::deserialize(d)?.map(|v| v.0))
}

fn de_plain_opt_option_vec_pull_request_reference_sigil<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<PullRequestReferenceSigil>>, D::Error> {
    Ok(<Option<de::Readable<PullRequestReferenceSigil>>>::deserialize(d)?.map(|v| v.0))
}

fn de_plain_vec_pull_request_review_verdict<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<PullRequestReviewVerdict>, D::Error> {
    Ok(<de::Readable<PullRequestReviewVerdict>>::deserialize(d)?.0)
}

fn default_pull_request_change_breakdown_docs() -> PullRequestChangeBreakdownCode {
    PullRequestChangeBreakdownCode {
        additions: 0,
        deletions: 0,
    }
}

fn de_null_default_pull_request_change_breakdown_code<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<PullRequestChangeBreakdownCode, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_else(default_pull_request_change_breakdown_docs))
}

fn check_string_3(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Min(1), Rule::Max(65536)])?;
    Ok(())
}

fn de_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_4(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::TrimAscii, Rule::NonBlank])?;
    Ok(())
}

fn de_string_4<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_4(&mut value).map_err(D::Error::custom)?;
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

fn check_option_string_2(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Min(1)])?;
    }
    Ok(())
}

fn de_option_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_option_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::required(d)?;
    check_option_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_5(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Min(1), Rule::Max(4096)])?;
    Ok(())
}

fn de_string_5<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_5(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_null_default_vec_pull_request_reference_candidate<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<PullRequestReferenceCandidate>, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_default())
}

fn check_option_vec_project_id(v: &mut Option<Vec<ProjectId>>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::max_items(x0.len(), 100)?;
    }
    Ok(())
}

fn de_option_vec_project_id<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<ProjectId>>, D::Error> {
    let mut value = <Option<Vec<ProjectId>>>::deserialize(d)?;
    check_option_vec_project_id(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_3(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank, Rule::Max(100)])?;
    }
    Ok(())
}

fn de_option_string_3_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_vec_string_2(v: &mut [String]) -> check::Checked {
    check::min_items(v.len(), 1)?;
    check::max_items(v.len(), 25)?;
    for x0 in v.iter_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank])?;
    }
    Ok(())
}

fn de_vec_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    let mut value = <Vec<String>>::deserialize(d)?;
    check_vec_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_vec_vec_string(v: &mut Option<Vec<Vec<String>>>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::max_items(x0.len(), 10)?;
        for x1 in x0.iter_mut() {
            check::max_items(x1.len(), 10)?;
            for x2 in x1.iter_mut() {
                check::text(x2, &[Rule::Trim, Rule::NonBlank, Rule::Max(200)])?;
            }
        }
    }
    Ok(())
}

fn de_option_vec_vec_string<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<Vec<String>>>, D::Error> {
    let mut value = <Option<Vec<Vec<String>>>>::deserialize(d)?;
    check_option_vec_vec_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_vec_string(v: &mut Option<Vec<String>>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::max_items(x0.len(), 10)?;
        for x1 in x0.iter_mut() {
            check::text(x1, &[Rule::Trim, Rule::NonBlank, Rule::Max(200)])?;
        }
    }
    Ok(())
}

fn de_option_vec_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<String>>, D::Error> {
    let mut value = <Option<Vec<String>>>::deserialize(d)?;
    check_option_vec_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_4(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank, Rule::Max(200)])?;
    }
    Ok(())
}

fn de_option_string_4<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_u64_3(v: &mut Option<u64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::SafeInt, Rule::Ge(1.0), Rule::Le(500.0)])?;
    }
    Ok(())
}

fn de_option_u64_3<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = <Option<u64>>::deserialize(d)?;
    check_option_u64_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_index_map_string_string(
    v: &mut Option<IndexMap<String, String>>,
) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::map_keys(x0, &[Rule::Trim, Rule::NonBlank])?;
        for x1 in x0.values_mut() {
            check::text(x1, &[Rule::Trim, Rule::NonBlank, Rule::Max(4096)])?;
        }
    }
    Ok(())
}

fn de_option_index_map_string_string<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<IndexMap<String, String>>, D::Error> {
    let mut value = <Option<IndexMap<String, String>>>::deserialize(d)?;
    check_option_index_map_string_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_index_map_string_string(v: &mut IndexMap<String, String>) -> check::Checked {
    check::map_keys(v, &[Rule::Trim, Rule::NonBlank])?;
    for x0 in v.values_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank])?;
    }
    Ok(())
}

fn de_index_map_string_string<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<IndexMap<String, String>, D::Error> {
    let mut value = <IndexMap<String, String>>::deserialize(d)?;
    check_index_map_string_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_index_map_string_string_2(v: &mut IndexMap<String, String>) -> check::Checked {
    check::map_keys(v, &[Rule::Trim, Rule::NonBlank])?;
    for x0 in v.values_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank, Rule::Max(4096)])?;
    }
    Ok(())
}

fn de_index_map_string_string_2<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<IndexMap<String, String>, D::Error> {
    let mut value = <IndexMap<String, String>>::deserialize(d)?;
    check_index_map_string_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_plain_opt_option_vec_pull_request_action<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<PullRequestAction>>, D::Error> {
    Ok(<Option<de::Readable<PullRequestAction>>>::deserialize(d)?.map(|v| v.0))
}

fn check_vec_pull_request_ref(v: &mut [PullRequestRef]) -> check::Checked {
    check::max_items(v.len(), 500)?;
    Ok(())
}

fn de_vec_pull_request_ref<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<PullRequestRef>, D::Error> {
    let mut value = <Vec<PullRequestRef>>::deserialize(d)?;
    check_vec_pull_request_ref(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_vec_pull_request_reviewer_request_input_(
    v: &mut [PullRequestReviewerRequestInputReviewersItem],
) -> check::Checked {
    check::min_items(v.len(), 1)?;
    check::max_items(v.len(), 25)?;
    Ok(())
}

fn de_vec_pull_request_reviewer_request_input_<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<PullRequestReviewerRequestInputReviewersItem>, D::Error> {
    let mut value = <Vec<PullRequestReviewerRequestInputReviewersItem>>::deserialize(d)?;
    check_vec_pull_request_reviewer_request_input_(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_vec_pull_request_set_files_viewed_input_(
    v: &mut [PullRequestSetFilesViewedInputFilesItem],
) -> check::Checked {
    check::max_items(v.len(), 500)?;
    Ok(())
}

fn de_vec_pull_request_set_files_viewed_input_<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<PullRequestSetFilesViewedInputFilesItem>, D::Error> {
    let mut value = <Vec<PullRequestSetFilesViewedInputFilesItem>>::deserialize(d)?;
    check_vec_pull_request_set_files_viewed_input_(&mut value).map_err(D::Error::custom)?;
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

fn check_string_6(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Max(65536)])?;
    Ok(())
}

fn de_string_6<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_6(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_6(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank, Rule::Max(1024)])?;
    }
    Ok(())
}

fn de_option_string_6<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_6(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_7(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Max(65536)])?;
    }
    Ok(())
}

fn de_option_string_7<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_7(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}
