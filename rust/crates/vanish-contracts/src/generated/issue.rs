//! Types of `packages/contracts/src/issue.ts`.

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
pub enum IssueCommentAudience {
Internal = "internal",
Public = "public",
}
}

string_enum! {
pub enum IssueEventKind {
Closed = "closed",
Reopened = "reopened",
Labeled = "labeled",
Unlabeled = "unlabeled",
Assigned = "assigned",
Unassigned = "unassigned",
Renamed = "renamed",
Referenced = "referenced",
StateChanged = "state-changed",
}
}

string_enum! {
pub enum IssueInvolvement {
All = "all",
Assigned = "assigned",
Authored = "authored",
Mentioned = "mentioned",
}
}

string_enum! {
pub enum IssueListSort {
Updated = "updated",
Created = "created",
}
}

string_enum! {
pub enum IssueListState {
All = "all",
Open = "open",
Closed = "closed",
}
}

string_enum! {
pub enum IssueStateCategory {
Open = "open",
Closed = "closed",
}
}

string_enum! {
pub enum IssueUnavailableReason {
ToolMissing = "tool-missing",
Unauthenticated = "unauthenticated",
TrackerUnsupported = "tracker-unsupported",
}
}

string_enum! {
pub enum ThreadIssueLinkSource {
Manual = "manual",
Agent = "agent",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueAssigneeCandidate {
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
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueCandidates {
    pub labels: Vec<IssueLabelCandidate>,
    pub assignees: Vec<IssueAssigneeCandidate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee_search: Option<bool>,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueLabelCandidate {
    #[serde(deserialize_with = "de_string")]
    pub name: String,
    #[serde(deserialize_with = "de::required")]
    pub color: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueCandidatesInput {
    pub project_id: ProjectId,
    pub tracker: IssueTrackerKind,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub host: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub scope: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub query: Option<String>,
}

text_newtype!(
    IssueTrackerKind,
    &[
        Rule::Trim,
        Rule::NonBlank,
        Rule::Max(64),
        Rule::Pattern("^[a-z][a-z0-9-]*$")
    ]
);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueCapabilities {
    pub create: bool,
    pub edit: bool,
    pub comment: bool,
    pub labels: bool,
    pub assignees: bool,
    pub reactions: bool,
    pub templates: bool,
    pub linked_pull_requests: bool,
    pub events: bool,
    pub search: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub internal_comments: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueComment {
    #[serde(deserialize_with = "de_string")]
    pub id: String,
    #[serde(deserialize_with = "de::required")]
    pub author: Option<PullRequestActor>,
    pub body: String,
    pub created_at: String,
    #[serde(deserialize_with = "de::required")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reactions: Option<Vec<PullRequestReaction>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub internal: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueCommentInput {
    pub project_id: ProjectId,
    pub tracker: IssueTrackerKind,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub host: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub scope: String,
    #[serde(deserialize_with = "de_string")]
    pub key: String,
    #[serde(deserialize_with = "de_string_2")]
    pub body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audience: Option<IssueCommentAudience>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueCommentsPage {
    pub comments: Vec<IssueComment>,
    #[serde(deserialize_with = "de_option_string_3")]
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueCommentsPageInput {
    pub project_id: ProjectId,
    pub tracker: IssueTrackerKind,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub host: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub scope: String,
    #[serde(deserialize_with = "de_string")]
    pub key: String,
    #[serde(deserialize_with = "de_string_3")]
    pub cursor: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueCreateInput {
    pub project_id: ProjectId,
    pub tracker: IssueTrackerKind,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub host: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub scope: String,
    #[serde(deserialize_with = "de_string_4")]
    pub title: String,
    #[serde(deserialize_with = "de_string_5")]
    pub body: String,
    #[serde(deserialize_with = "de_vec_string")]
    pub labels: Vec<String>,
    #[serde(deserialize_with = "de_vec_string_2")]
    pub assignees: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueCreateResult {
    #[serde(deserialize_with = "de_string")]
    pub key: String,
    #[serde(deserialize_with = "de_string")]
    pub display_key: String,
    #[serde(deserialize_with = "de_string")]
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueDetail {
    pub tracker: IssueTrackerKind,
    #[serde(deserialize_with = "de_string")]
    pub host: String,
    #[serde(deserialize_with = "de_string")]
    pub scope: String,
    #[serde(deserialize_with = "de_string")]
    pub key: String,
    #[serde(deserialize_with = "de_string")]
    pub display_key: String,
    #[serde(deserialize_with = "de_string")]
    pub title: String,
    #[serde(deserialize_with = "de_string")]
    pub url: String,
    #[serde(deserialize_with = "de::required")]
    pub author: Option<PullRequestActor>,
    pub state: IssueState,
    pub created_at: String,
    pub updated_at: String,
    #[serde(deserialize_with = "de::required")]
    pub closed_at: Option<String>,
    pub assignees: Vec<PullRequestActor>,
    pub labels: Vec<PullRequestLabel>,
    #[serde(deserialize_with = "de_u64")]
    pub comment_count: u64,
    pub project_id: ProjectId,
    #[serde(deserialize_with = "de_string")]
    pub project_title: String,
    pub writable: bool,
    pub capabilities: IssueCapabilities,
    pub viewer_permissions: IssueViewerPermissions,
    pub states: Vec<IssueState>,
    #[serde(deserialize_with = "de_option_string_3")]
    pub viewer: Option<String>,
    pub body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reactions: Option<Vec<PullRequestReaction>>,
    pub comments: Vec<IssueComment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment_audiences: Option<bool>,
    #[serde(deserialize_with = "de_option_string_3")]
    pub comments_cursor: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub comments_unavailable: Option<bool>,
    pub events: Vec<IssueEvent>,
    pub linked_pull_requests: Vec<IssueLinkedPullRequest>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueState {
    pub category: IssueStateCategory,
    #[serde(deserialize_with = "de_string")]
    pub name: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub close_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueViewerPermissions {
    pub set_state: bool,
    pub comment: bool,
    pub edit: bool,
    pub labels: bool,
    pub assignees: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueEvent {
    #[serde(deserialize_with = "de_string")]
    pub id: String,
    pub kind: IssueEventKind,
    #[serde(deserialize_with = "de::required")]
    pub actor: Option<PullRequestActor>,
    pub created_at: String,
    #[serde(deserialize_with = "de_option_string_3")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<IssueEventReference>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueEventReference {
    #[serde(deserialize_with = "de_string")]
    pub repository: String,
    #[serde(deserialize_with = "de_u64_2")]
    pub number: u64,
    pub kind: IssueEventReferenceKind,
    #[serde(deserialize_with = "de_string")]
    pub url: String,
}

string_enum! {
pub enum IssueEventReferenceKind {
Issue = "issue",
PullRequest = "pull-request",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueLinkedPullRequest {
    #[serde(deserialize_with = "de_string")]
    pub repository: String,
    #[serde(deserialize_with = "de_u64_2")]
    pub number: u64,
    #[serde(deserialize_with = "de_string")]
    pub title: String,
    #[serde(deserialize_with = "de_string")]
    pub url: String,
    pub state: PullRequestState,
    pub is_draft: bool,
    pub closes_issue: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueDetailInput {
    pub project_id: ProjectId,
    pub tracker: IssueTrackerKind,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub host: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub scope: String,
    #[serde(deserialize_with = "de_string")]
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueExternalTemplate {
    #[serde(deserialize_with = "de_string")]
    pub name: String,
    pub about: String,
    #[serde(deserialize_with = "de_string")]
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueLinkedThreadsResult {
    pub threads: Vec<IssueLinkedThreadsResultThreadsItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueLinkedThreadsResultThreadsItem {
    pub id: ThreadId,
    pub project_id: ProjectId,
    pub title: String,
    #[serde(deserialize_with = "de::required")]
    pub archived_at: Option<String>,
    pub settled: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueListEntry {
    pub tracker: IssueTrackerKind,
    #[serde(deserialize_with = "de_string")]
    pub host: String,
    #[serde(deserialize_with = "de_string")]
    pub scope: String,
    #[serde(deserialize_with = "de_string")]
    pub key: String,
    #[serde(deserialize_with = "de_string")]
    pub display_key: String,
    #[serde(deserialize_with = "de_string")]
    pub title: String,
    #[serde(deserialize_with = "de_string")]
    pub url: String,
    #[serde(deserialize_with = "de::required")]
    pub author: Option<PullRequestActor>,
    pub state: IssueState,
    pub created_at: String,
    pub updated_at: String,
    #[serde(deserialize_with = "de::required")]
    pub closed_at: Option<String>,
    pub assignees: Vec<PullRequestActor>,
    pub labels: Vec<PullRequestLabel>,
    #[serde(deserialize_with = "de_u64")]
    pub comment_count: u64,
    pub project_id: ProjectId,
    #[serde(deserialize_with = "de_string")]
    pub project_title: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueListInput {
    pub state: IssueListState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub involvement: Option<IssueInvolvement>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<ProjectId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_project_id"
    )]
    pub exclude_project_ids: Option<Vec<ProjectId>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub host: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub limit: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_index_map_string_string"
    )]
    pub cursors: Option<IndexMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_3_2"
    )]
    pub query: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_string"
    )]
    pub labels: Option<Vec<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_4"
    )]
    pub assignee: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort: Option<IssueListSort>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueListProjectError {
    pub project_id: ProjectId,
    #[serde(deserialize_with = "de_string")]
    pub project_title: String,
    #[serde(deserialize_with = "de_string")]
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueListResult {
    #[serde(deserialize_with = "de_index_map_string_string")]
    pub viewers: IndexMap<String, String>,
    pub trackers: Vec<IssueTrackerSummary>,
    pub entries: Vec<IssueListEntry>,
    pub errors: Vec<IssueListProjectError>,
    #[serde(deserialize_with = "de_index_map_string_string_2")]
    pub next_cursors: IndexMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scopes: Option<Vec<IssueScopeRef>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueTrackerSummary {
    pub tracker: IssueTrackerKind,
    #[serde(deserialize_with = "de_string")]
    pub host: String,
    #[serde(deserialize_with = "de_u64_2")]
    pub project_count: u64,
    #[serde(deserialize_with = "de::required")]
    pub capabilities: Option<IssueCapabilities>,
    pub configured: bool,
    #[serde(deserialize_with = "de_option_string_3")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueScopeRef {
    pub project_id: ProjectId,
    pub tracker: IssueTrackerKind,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub host: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub scope: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueOperationError {
    #[serde(rename = "_tag")]
    pub tag: lit::IssueOperationError,
    pub operation: String,
    #[serde(deserialize_with = "de_string")]
    pub detail: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<IssueOperationErrorReason>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "json::numbers"
    )]
    pub retry_at: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub cause: Option<Value>,
}

string_enum! {
pub enum IssueOperationErrorReason {
NotFound = "not-found",
ReadOnly = "read-only",
RateLimited = "rate-limited",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueReactionInput {
    pub project_id: ProjectId,
    pub tracker: IssueTrackerKind,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub host: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub scope: String,
    #[serde(deserialize_with = "de_string")]
    pub key: String,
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
pub struct IssueRef {
    pub project_id: ProjectId,
    pub tracker: IssueTrackerKind,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub host: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub scope: String,
    #[serde(deserialize_with = "de_string")]
    pub key: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueSetStateInput {
    pub project_id: ProjectId,
    pub tracker: IssueTrackerKind,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub host: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub scope: String,
    #[serde(deserialize_with = "de_string")]
    pub key: String,
    #[serde(deserialize_with = "de_string")]
    pub state: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueSummariesInput {
    pub project_id: ProjectId,
    pub tracker: IssueTrackerKind,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub host: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub scope: String,
    #[serde(deserialize_with = "de_vec_string_3")]
    pub keys: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueSummary {
    pub tracker: IssueTrackerKind,
    #[serde(deserialize_with = "de_string")]
    pub host: String,
    #[serde(deserialize_with = "de_string")]
    pub scope: String,
    #[serde(deserialize_with = "de_string")]
    pub key: String,
    #[serde(deserialize_with = "de_string")]
    pub display_key: String,
    #[serde(deserialize_with = "de_string")]
    pub title: String,
    #[serde(deserialize_with = "de_string")]
    pub url: String,
    #[serde(deserialize_with = "de::required")]
    pub author: Option<PullRequestActor>,
    pub state: IssueState,
    pub created_at: String,
    pub updated_at: String,
    #[serde(deserialize_with = "de::required")]
    pub closed_at: Option<String>,
    pub assignees: Vec<PullRequestActor>,
    pub labels: Vec<PullRequestLabel>,
    #[serde(deserialize_with = "de_u64")]
    pub comment_count: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueTemplate {
    #[serde(deserialize_with = "de_string")]
    pub key: String,
    #[serde(deserialize_with = "de_string")]
    pub name: String,
    pub about: String,
    pub title: String,
    pub body: String,
    #[serde(deserialize_with = "de_vec_string_4")]
    pub labels: Vec<String>,
    #[serde(deserialize_with = "de_vec_string_4")]
    pub assignees: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueTemplateList {
    pub templates: Vec<IssueTemplate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_templates: Option<Vec<IssueExternalTemplate>>,
    pub blank_issues_enabled: bool,
}

text_newtype!(
    IssueTrackerAccountId,
    &[
        Rule::Trim,
        Rule::NonBlank,
        Rule::Max(64),
        Rule::Pattern("^[a-z0-9][a-z0-9-]*$")
    ]
);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueTrackerBindProjectInput {
    pub project_id: ProjectId,
    #[serde(deserialize_with = "de::required")]
    pub binding: Option<IssueTrackerProjectBinding>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub account_id: Option<IssueTrackerAccountId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueTrackerProjectBinding {
    pub tracker: IssueTrackerKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<IssueTrackerAccountId>,
    #[serde(deserialize_with = "de_string")]
    pub scope: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_string_2"
    )]
    pub additional_scopes: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueTrackerConnectInput {
    pub tracker: IssueTrackerKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<IssueTrackerAccountId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub add_account: Option<bool>,
    #[serde(deserialize_with = "de_option_string_5")]
    pub token: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_index_map_string_string_2"
    )]
    pub fields: Option<IndexMap<String, String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueTrackerConnection {
    pub tracker: IssueTrackerKind,
    #[serde(deserialize_with = "de_string")]
    pub display_name: String,
    #[serde(deserialize_with = "de_string")]
    pub host: String,
    #[serde(deserialize_with = "de_string")]
    pub scope_noun: String,
    pub credential: IssueTrackerConnectionCredential,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<IssueTrackerAccountId>,
    pub connected: bool,
    #[serde(deserialize_with = "de_option_string_3")]
    pub account: Option<String>,
    #[serde(deserialize_with = "de_option_string_3")]
    pub detail: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub workspace: Option<String>,
    pub scopes: Vec<IssueTrackerScope>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fields: Option<IndexMap<String, String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueTrackerConnectionCredential {
    #[serde(deserialize_with = "de_string")]
    pub label: String,
    #[serde(deserialize_with = "de_option_string_3")]
    pub help_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fields: Option<Vec<IssueTrackerConnectionCredentialFieldsItem>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueTrackerConnectionCredentialFieldsItem {
    #[serde(deserialize_with = "de_string")]
    pub key: String,
    #[serde(deserialize_with = "de_string")]
    pub label: String,
    #[serde(deserialize_with = "de_option_string_3")]
    pub placeholder: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueTrackerScope {
    #[serde(deserialize_with = "de_string")]
    pub key: String,
    #[serde(deserialize_with = "de_string")]
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueTrackerConnectionError {
    #[serde(rename = "_tag")]
    pub tag: lit::IssueTrackerConnectionError,
    pub tracker: IssueTrackerKind,
    pub reason: IssueTrackerConnectionErrorReason,
    #[serde(deserialize_with = "de_string")]
    pub detail: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub cause: Option<Value>,
}

string_enum! {
pub enum IssueTrackerConnectionErrorReason {
UnknownTracker = "unknown-tracker",
Rejected = "rejected",
Failed = "failed",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueTrackerConnectionList {
    pub trackers: Vec<IssueTrackerConnection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accounts: Option<Vec<IssueTrackerConnection>>,
    pub bindings: IndexMap<ProjectId, IssueTrackerProjectBinding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_bindings: Option<IndexMap<ProjectId, IssueTrackerProjectBinding>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueUnavailableError {
    #[serde(rename = "_tag")]
    pub tag: lit::IssueUnavailableError,
    pub reason: IssueUnavailableReason,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracker: Option<IssueTrackerKind>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub cause: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueUpdateInput {
    pub project_id: ProjectId,
    pub tracker: IssueTrackerKind,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub host: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub scope: String,
    #[serde(deserialize_with = "de_string")]
    pub key: String,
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
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_string_3"
    )]
    pub labels: Option<Vec<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_string_4"
    )]
    pub assignees: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StandaloneIssueTrackerDescriptor {
    pub tracker: IssueTrackerKind,
    #[serde(deserialize_with = "de_string")]
    pub display_name: String,
    #[serde(deserialize_with = "de_string")]
    pub host: String,
    #[serde(deserialize_with = "de_string")]
    pub scope_noun: String,
    pub credential: IssueTrackerConnectionCredential,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadIssueKey {
    pub tracker: IssueTrackerKind,
    #[serde(deserialize_with = "de_string")]
    pub host: String,
    #[serde(deserialize_with = "de_string")]
    pub scope: String,
    #[serde(deserialize_with = "de_string")]
    pub key: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadIssueLink {
    pub tracker: IssueTrackerKind,
    #[serde(deserialize_with = "de_string")]
    pub host: String,
    #[serde(deserialize_with = "de_string")]
    pub scope: String,
    #[serde(deserialize_with = "de_string")]
    pub key: String,
    pub project_id: ProjectId,
    #[serde(deserialize_with = "de_string")]
    pub url: String,
    pub source: ThreadIssueLinkSource,
    pub linked_at: String,
    #[serde(deserialize_with = "de_string")]
    pub display_key: String,
    #[serde(deserialize_with = "de_string")]
    pub title: String,
}

pub type IssueActor = PullRequestActor;

pub type IssueLabel = PullRequestLabel;

pub type IssueReaction = PullRequestReaction;

pub type IssueReactionContent = PullRequestReactionContent;

pub type IssueListCursors = IndexMap<String, String>;

fn check_string(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank])?;
    Ok(())
}

fn de_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string(&mut value).map_err(D::Error::custom)?;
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

fn check_option_string_2(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Max(320)])?;
    }
    Ok(())
}

fn de_option_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_2(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Min(1), Rule::Max(65536)])?;
    Ok(())
}

fn de_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_option_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::required(d)?;
    check_option_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_3(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(4096)])?;
    Ok(())
}

fn de_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_4(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(1024)])?;
    Ok(())
}

fn de_string_4<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_5(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Max(65536)])?;
    Ok(())
}

fn de_string_5<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_5(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_vec_string(v: &mut [String]) -> check::Checked {
    check::max_items(v.len(), 50)?;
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

fn check_vec_string_2(v: &mut [String]) -> check::Checked {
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

fn check_option_vec_project_id(v: &mut Option<Vec<ProjectId>>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::max_items(x0.len(), 1000)?;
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

fn check_option_u64(v: &mut Option<u64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::SafeInt, Rule::Ge(1.0), Rule::Le(200.0)])?;
    }
    Ok(())
}

fn de_option_u64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = <Option<u64>>::deserialize(d)?;
    check_option_u64(&mut value).map_err(D::Error::custom)?;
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

fn check_option_string_3(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank, Rule::Max(200)])?;
    }
    Ok(())
}

fn de_option_string_3_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_vec_string(v: &mut Option<Vec<String>>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::max_items(x0.len(), 20)?;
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
        check::text(x0, &[Rule::Trim, Rule::NonBlank, Rule::Max(320)])?;
    }
    Ok(())
}

fn de_option_string_4<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_4(&mut value).map_err(D::Error::custom)?;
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

fn check_vec_string_3(v: &mut [String]) -> check::Checked {
    check::min_items(v.len(), 1)?;
    check::max_items(v.len(), 64)?;
    for x0 in v.iter_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank, Rule::Max(128)])?;
    }
    Ok(())
}

fn de_vec_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    let mut value = <Vec<String>>::deserialize(d)?;
    check_vec_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_vec_string_4(v: &mut [String]) -> check::Checked {
    for x0 in v.iter_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank])?;
    }
    Ok(())
}

fn de_vec_string_4<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    let mut value = <Vec<String>>::deserialize(d)?;
    check_vec_string_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_vec_string_2(v: &mut Option<Vec<String>>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::max_items(x0.len(), 250)?;
        for x1 in x0.iter_mut() {
            check::text(x1, &[Rule::Trim, Rule::NonBlank])?;
        }
    }
    Ok(())
}

fn de_option_vec_string_2<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<String>>, D::Error> {
    let mut value = de::some(d)?;
    check_option_vec_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_5(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank, Rule::Max(4096)])?;
    }
    Ok(())
}

fn de_option_string_5<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::required(d)?;
    check_option_string_5(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_index_map_string_string_2(
    v: &mut Option<IndexMap<String, String>>,
) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        for x1 in x0.values_mut() {
            check::text(x1, &[Rule::Trim, Rule::NonBlank, Rule::Max(512)])?;
        }
    }
    Ok(())
}

fn de_option_index_map_string_string_2<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<IndexMap<String, String>>, D::Error> {
    let mut value = <Option<IndexMap<String, String>>>::deserialize(d)?;
    check_option_index_map_string_string_2(&mut value).map_err(D::Error::custom)?;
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

fn check_option_vec_string_3(v: &mut Option<Vec<String>>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::max_items(x0.len(), 50)?;
        for x1 in x0.iter_mut() {
            check::text(x1, &[Rule::Trim, Rule::NonBlank])?;
        }
    }
    Ok(())
}

fn de_option_vec_string_3<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<String>>, D::Error> {
    let mut value = <Option<Vec<String>>>::deserialize(d)?;
    check_option_vec_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_vec_string_4(v: &mut Option<Vec<String>>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::max_items(x0.len(), 25)?;
        for x1 in x0.iter_mut() {
            check::text(x1, &[Rule::Trim, Rule::NonBlank])?;
        }
    }
    Ok(())
}

fn de_option_vec_string_4<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<String>>, D::Error> {
    let mut value = <Option<Vec<String>>>::deserialize(d)?;
    check_option_vec_string_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}
