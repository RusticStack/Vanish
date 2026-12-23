//! Types of `packages/contracts/src/milestones.ts`.

use crate::check::{self, Rule};
use crate::de;
use crate::lit;
#[allow(unused_imports)]
use crate::*;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

string_enum! {
pub enum MilestoneEventType {
ThreadRunSettled = "thread.run_settled",
ThreadNeedsInput = "thread.needs_input",
ThreadInputResolved = "thread.input_resolved",
PrWatchWake = "pr.watch_wake",
WorkflowRunStarted = "workflow.run_started",
WorkflowNeedsInput = "workflow.needs_input",
WorkflowInputResolved = "workflow.input_resolved",
WorkflowRunPaused = "workflow.run_paused",
WorkflowRunResumed = "workflow.run_resumed",
WorkflowRunEnded = "workflow.run_ended",
}
}

string_enum! {
pub enum MilestoneInputKind {
UserInput = "user_input",
Approval = "approval",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MilestoneActor {
    pub r#type: OrchestrationV2Actor,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub label: Option<String>,
}

tagged_union! {
pub enum MilestoneEvent: "type" {
ThreadRunSettled(Box<MilestoneEventThreadRunSettled>) = Some("thread.run_settled"),
ThreadNeedsInput(Box<MilestoneEventThreadNeedsInput>) = Some("thread.needs_input"),
ThreadInputResolved(Box<MilestoneEventThreadInputResolved>) = Some("thread.input_resolved"),
PrWatchWake(Box<MilestoneEventPrWatchWake>) = Some("pr.watch_wake"),
WorkflowRunStarted(Box<MilestoneEventWorkflowRunStarted>) = Some("workflow.run_started"),
WorkflowNeedsInput(Box<MilestoneEventWorkflowNeedsInput>) = Some("workflow.needs_input"),
WorkflowInputResolved(Box<MilestoneEventWorkflowInputResolved>) = Some("workflow.input_resolved"),
WorkflowRunPaused(Box<MilestoneEventWorkflowRunPaused>) = Some("workflow.run_paused"),
WorkflowRunResumed(Box<MilestoneEventWorkflowRunResumed>) = Some("workflow.run_resumed"),
WorkflowRunEnded(Box<MilestoneEventWorkflowRunEnded>) = Some("workflow.run_ended"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MilestoneEventThreadRunSettled {
    pub id: MilestoneId,
    pub occurred_at: String,
    #[serde(deserialize_with = "de::required")]
    pub project_id: Option<ProjectId>,
    #[serde(deserialize_with = "de::required")]
    pub thread_id: Option<ThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub parent_thread_id: Option<ThreadId>,
    pub actor: MilestoneActor,
    pub is_subagent_child: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub workflow_run_id: Option<String>,
    pub r#type: lit::ThreadRunSettled,
    pub run_id: RunId,
    pub outcome: MilestoneEventThreadRunSettledOutcome,
}

text_newtype!(MilestoneId, &[Rule::Trim, Rule::NonBlank]);

string_enum! {
pub enum MilestoneEventThreadRunSettledOutcome {
Completed = "completed",
Failed = "failed",
Interrupted = "interrupted",
Cancelled = "cancelled",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MilestoneEventThreadNeedsInput {
    pub id: MilestoneId,
    pub occurred_at: String,
    #[serde(deserialize_with = "de::required")]
    pub project_id: Option<ProjectId>,
    #[serde(deserialize_with = "de::required")]
    pub thread_id: Option<ThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub parent_thread_id: Option<ThreadId>,
    pub actor: MilestoneActor,
    pub is_subagent_child: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub workflow_run_id: Option<String>,
    pub r#type: lit::ThreadNeedsInput,
    pub request_id: RuntimeRequestId,
    pub kind: MilestoneInputKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MilestoneEventThreadInputResolved {
    pub id: MilestoneId,
    pub occurred_at: String,
    #[serde(deserialize_with = "de::required")]
    pub project_id: Option<ProjectId>,
    #[serde(deserialize_with = "de::required")]
    pub thread_id: Option<ThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub parent_thread_id: Option<ThreadId>,
    pub actor: MilestoneActor,
    pub is_subagent_child: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub workflow_run_id: Option<String>,
    pub r#type: lit::ThreadInputResolved,
    pub request_id: RuntimeRequestId,
    pub kind: MilestoneInputKind,
    pub resolution: MilestoneEventThreadInputResolvedResolution,
}

string_enum! {
pub enum MilestoneEventThreadInputResolvedResolution {
Resolved = "resolved",
Expired = "expired",
Cancelled = "cancelled",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MilestoneEventPrWatchWake {
    pub id: MilestoneId,
    pub occurred_at: String,
    #[serde(deserialize_with = "de::required")]
    pub project_id: Option<ProjectId>,
    #[serde(deserialize_with = "de::required")]
    pub thread_id: Option<ThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub parent_thread_id: Option<ThreadId>,
    pub actor: MilestoneActor,
    pub is_subagent_child: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub workflow_run_id: Option<String>,
    pub r#type: lit::PrWatchWake,
    pub pull_requests: Vec<ThreadPullRequestKey>,
    pub outcome: MonitorNotificationSourcePullRequestSectionOutcome,
    pub summary: String,
    pub watch_ended: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MilestoneEventWorkflowRunStarted {
    pub id: MilestoneId,
    pub occurred_at: String,
    #[serde(deserialize_with = "de::required")]
    pub project_id: Option<ProjectId>,
    #[serde(deserialize_with = "de::required")]
    pub thread_id: Option<ThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub parent_thread_id: Option<ThreadId>,
    pub actor: MilestoneActor,
    pub is_subagent_child: bool,
    #[serde(deserialize_with = "de_string")]
    pub workflow_run_id: String,
    #[serde(deserialize_with = "de_string")]
    pub workflow: String,
    pub run_title: String,
    #[serde(deserialize_with = "de_option_string_2")]
    pub parent_workflow_run_id: Option<String>,
    pub r#type: lit::WorkflowRunStarted,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MilestoneEventWorkflowNeedsInput {
    pub id: MilestoneId,
    pub occurred_at: String,
    #[serde(deserialize_with = "de::required")]
    pub project_id: Option<ProjectId>,
    #[serde(deserialize_with = "de::required")]
    pub thread_id: Option<ThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub parent_thread_id: Option<ThreadId>,
    pub actor: MilestoneActor,
    pub is_subagent_child: bool,
    #[serde(deserialize_with = "de_string")]
    pub workflow_run_id: String,
    #[serde(deserialize_with = "de_string")]
    pub workflow: String,
    pub run_title: String,
    #[serde(deserialize_with = "de_option_string_2")]
    pub parent_workflow_run_id: Option<String>,
    pub r#type: lit::WorkflowNeedsInput,
    #[serde(deserialize_with = "de_string")]
    pub step: String,
    pub question: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MilestoneEventWorkflowInputResolved {
    pub id: MilestoneId,
    pub occurred_at: String,
    #[serde(deserialize_with = "de::required")]
    pub project_id: Option<ProjectId>,
    #[serde(deserialize_with = "de::required")]
    pub thread_id: Option<ThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub parent_thread_id: Option<ThreadId>,
    pub actor: MilestoneActor,
    pub is_subagent_child: bool,
    #[serde(deserialize_with = "de_string")]
    pub workflow_run_id: String,
    #[serde(deserialize_with = "de_string")]
    pub workflow: String,
    pub run_title: String,
    #[serde(deserialize_with = "de_option_string_2")]
    pub parent_workflow_run_id: Option<String>,
    pub r#type: lit::WorkflowInputResolved,
    #[serde(deserialize_with = "de_string")]
    pub step: String,
    pub resolution: MilestoneEventWorkflowInputResolvedResolution,
}

string_enum! {
pub enum MilestoneEventWorkflowInputResolvedResolution {
Answered = "answered",
Expired = "expired",
Withdrawn = "withdrawn",
Cancelled = "cancelled",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MilestoneEventWorkflowRunPaused {
    pub id: MilestoneId,
    pub occurred_at: String,
    #[serde(deserialize_with = "de::required")]
    pub project_id: Option<ProjectId>,
    #[serde(deserialize_with = "de::required")]
    pub thread_id: Option<ThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub parent_thread_id: Option<ThreadId>,
    pub actor: MilestoneActor,
    pub is_subagent_child: bool,
    #[serde(deserialize_with = "de_string")]
    pub workflow_run_id: String,
    #[serde(deserialize_with = "de_string")]
    pub workflow: String,
    pub run_title: String,
    #[serde(deserialize_with = "de_option_string_2")]
    pub parent_workflow_run_id: Option<String>,
    pub r#type: lit::WorkflowRunPaused,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MilestoneEventWorkflowRunResumed {
    pub id: MilestoneId,
    pub occurred_at: String,
    #[serde(deserialize_with = "de::required")]
    pub project_id: Option<ProjectId>,
    #[serde(deserialize_with = "de::required")]
    pub thread_id: Option<ThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub parent_thread_id: Option<ThreadId>,
    pub actor: MilestoneActor,
    pub is_subagent_child: bool,
    #[serde(deserialize_with = "de_string")]
    pub workflow_run_id: String,
    #[serde(deserialize_with = "de_string")]
    pub workflow: String,
    pub run_title: String,
    #[serde(deserialize_with = "de_option_string_2")]
    pub parent_workflow_run_id: Option<String>,
    pub r#type: lit::WorkflowRunResumed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MilestoneEventWorkflowRunEnded {
    pub id: MilestoneId,
    pub occurred_at: String,
    #[serde(deserialize_with = "de::required")]
    pub project_id: Option<ProjectId>,
    #[serde(deserialize_with = "de::required")]
    pub thread_id: Option<ThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub parent_thread_id: Option<ThreadId>,
    pub actor: MilestoneActor,
    pub is_subagent_child: bool,
    #[serde(deserialize_with = "de_string")]
    pub workflow_run_id: String,
    #[serde(deserialize_with = "de_string")]
    pub workflow: String,
    pub run_title: String,
    #[serde(deserialize_with = "de_option_string_2")]
    pub parent_workflow_run_id: Option<String>,
    pub r#type: lit::WorkflowRunEnded,
    pub outcome: MilestoneEventWorkflowRunEndedOutcome,
    #[serde(deserialize_with = "de::required")]
    pub detail: Option<String>,
}

string_enum! {
pub enum MilestoneEventWorkflowRunEndedOutcome {
Completed = "completed",
Stopped = "stopped",
Skipped = "skipped",
Cancelled = "cancelled",
}
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MilestoneFilter {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub types: Option<Vec<MilestoneEventType>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_ids: Option<Vec<ProjectId>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_ids: Option<Vec<ThreadId>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_string"
    )]
    pub workflows: Option<Vec<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_string"
    )]
    pub workflow_run_ids: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub include_subagent_children: Option<bool>,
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

fn de_option_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::required(d)?;
    check_option_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_vec_string(v: &mut Option<Vec<String>>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        for x1 in x0.iter_mut() {
            check::text(x1, &[Rule::Trim, Rule::NonBlank])?;
        }
    }
    Ok(())
}

fn de_option_vec_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<String>>, D::Error> {
    let mut value = <Option<Vec<String>>>::deserialize(d)?;
    check_option_vec_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}
