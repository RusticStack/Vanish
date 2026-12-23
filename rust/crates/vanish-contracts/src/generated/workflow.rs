//! Types of `packages/contracts/src/workflow.ts`.

use crate::de;
use crate::json;
use crate::lit;
#[allow(unused_imports)]
use crate::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;

string_enum! {
pub enum WorkflowRunStatus {
Running = "running",
Waiting = "waiting",
Paused = "paused",
Completed = "completed",
Stopped = "stopped",
Skipped = "skipped",
Cancelled = "cancelled",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowAnswerInput {
    pub run_id: String,
    pub name: String,
    pub choice: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowCounts {
    #[serde(serialize_with = "json::numbers")]
    pub needs_you: f64,
    #[serde(serialize_with = "json::numbers")]
    pub active: f64,
    #[serde(serialize_with = "json::numbers")]
    pub total: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowDefinitionChangeResult {
    pub changed: bool,
    pub problems: Vec<WorkflowDefinitionProblem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowDefinitionProblem {
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "json::numbers"
    )]
    pub line: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowDefinitionDeleteInput {
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowDefinitionFile {
    pub name: String,
    pub source: String,
    pub workflows: Vec<String>,
    pub problems: Vec<WorkflowDefinitionProblem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowDefinitionFiles {
    pub directory: String,
    pub single: bool,
    pub files: Vec<WorkflowDefinitionFile>,
    pub problems: Vec<WorkflowDefinitionProblem>,
    #[serde(serialize_with = "json::numbers")]
    pub revision: f64,
    #[serde(deserialize_with = "de::required")]
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct WorkflowDefinitionGetInput {}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowDefinitionSaveInput {
    pub name: String,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowDefinitionState {
    #[serde(serialize_with = "json::numbers")]
    pub revision: f64,
    #[serde(deserialize_with = "de::required")]
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowHook {
    pub workflow: String,
    pub name: String,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowQuestion {
    pub run_id: String,
    pub name: String,
    pub request: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    pub asked_at: String,
    #[serde(deserialize_with = "de::required")]
    pub thread: Option<WorkflowQuestionThread>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowQuestionThread {
    pub thread_id: String,
    #[serde(deserialize_with = "de::required")]
    pub environment_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowRequestError {
    #[serde(rename = "_tag")]
    pub tag: lit::WorkflowRequestError,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowRun {
    pub run_id: String,
    pub workflow: String,
    #[serde(serialize_with = "json::numbers")]
    pub version: f64,
    pub title: String,
    pub status: WorkflowRunStatus,
    #[serde(deserialize_with = "de::required")]
    pub detail: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub result: Option<Value>,
    #[serde(serialize_with = "json::numbers")]
    pub pauses: f64,
    pub retired: bool,
    #[serde(deserialize_with = "de::required")]
    pub resumes_at: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub parent_run_id: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub parent_step: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<WorkflowRunSubject>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<WorkflowRunProgress>,
    pub started_at: String,
    pub updated_at: String,
    #[serde(deserialize_with = "de::required")]
    pub ended_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowRunSubject {
    pub kind: String,
    pub key: String,
    pub address: Value,
    pub title: String,
    #[serde(deserialize_with = "de::required")]
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowRunProgress {
    #[serde(serialize_with = "json::numbers")]
    pub done: f64,
    #[serde(serialize_with = "json::numbers")]
    pub failed: f64,
    #[serde(deserialize_with = "de::required")]
    pub step: Option<WorkflowRunProgressStep>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowRunProgressStep {
    pub name: String,
    pub kind: String,
    pub status: String,
    pub started_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowRunCancelInput {
    pub run_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowRunDetail {
    pub run: WorkflowRun,
    pub steps: Vec<WorkflowStep>,
    pub references: Vec<WorkflowRunReference>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub questions: Option<Vec<WorkflowQuestion>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub children: Option<Vec<WorkflowRun>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowStep {
    pub name: String,
    pub kind: WorkflowStepKind,
    pub status: WorkflowStepStatus,
    #[serde(serialize_with = "json::numbers")]
    pub attempts: f64,
    #[serde(deserialize_with = "de::required")]
    pub detail: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub thread_id: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub environment_id: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub result: Option<Value>,
    #[serde(deserialize_with = "de::required")]
    pub said: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "json::numbers"
    )]
    pub ahead: Option<f64>,
    pub started_at: String,
    #[serde(deserialize_with = "de::required")]
    pub ended_at: Option<String>,
}

string_enum! {
pub enum WorkflowStepKind {
Step = "step",
Wait = "wait",
Agent = "agent",
Ask = "ask",
Sleep = "sleep",
Queue = "queue",
}
}

string_enum! {
pub enum WorkflowStepStatus {
Running = "running",
Completed = "completed",
Failed = "failed",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowRunReference {
    pub kind: String,
    pub key: String,
    pub address: Value,
    pub title: String,
    #[serde(deserialize_with = "de::required")]
    pub url: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub state: Option<String>,
    pub steps: Vec<String>,
    pub origin: WorkflowRunReferenceOrigin,
}

string_enum! {
pub enum WorkflowRunReferenceOrigin {
Trigger = "trigger",
Step = "step",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowRunGetInput {
    pub run_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowRunResumeInput {
    pub run_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowRunsAbout {
    pub runs: Vec<WorkflowRun>,
    pub questions: Vec<WorkflowQuestion>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowRunsAboutInput {
    pub subject: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub issue: Option<IssueRef>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub pull_request: Option<PullRequestRef>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowRunsChange {
    #[serde(rename = "_tag")]
    pub tag: lit::Changed,
    pub runs: Vec<WorkflowRun>,
    pub removed: Vec<String>,
    pub questions: Vec<WorkflowQuestion>,
    pub closed: Vec<WorkflowRunsChangeClosedItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unlisted: Option<WorkflowRunsUnlisted>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowRunsChangeClosedItem {
    pub run_id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowRunsUnlisted {
    #[serde(serialize_with = "json::numbers")]
    pub runs: f64,
    #[serde(serialize_with = "json::numbers")]
    pub questions: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowRunsSnapshot {
    pub workflows: Vec<WorkflowSummary>,
    pub runs: Vec<WorkflowRun>,
    pub questions: Vec<WorkflowQuestion>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub definition: Option<WorkflowDefinitionState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unlisted: Option<WorkflowRunsUnlisted>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowSummary {
    pub name: String,
    #[serde(serialize_with = "json::numbers")]
    pub version: f64,
    pub triggers: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asks: Option<Vec<WorkflowSummaryAsksItem>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowSummaryAsksItem {
    pub kind: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowRunsSubscribeInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub changes: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum WorkflowRunsUpdate {
    WorkflowRunsSnapshot(WorkflowRunsSnapshot),
    WorkflowRunsChange(WorkflowRunsChange),
}

pub type WorkflowIssueAddress = IssueRef;

pub type WorkflowPullRequestAddress = PullRequestRef;
