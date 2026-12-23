//! Types of `packages/contracts/src/worktreeMcp.ts`.

use crate::check::{self, Rule};
use crate::de;
use crate::lit;
#[allow(unused_imports)]
use crate::*;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

tagged_union! {
pub enum WorktreeMcpContinuationStatus: "status" {
Scheduled(WorktreeMcpContinuationStatusScheduled) = Some("scheduled"),
Skipped(WorktreeMcpContinuationStatusSkipped) = Some("skipped"),
Failed(WorktreeMcpContinuationStatusFailed) = Some("failed"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeMcpContinuationStatusScheduled {
    pub status: lit::Scheduled,
    pub delivery: OrchestratorMcpThreadSendResultDelivery,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeMcpContinuationStatusSkipped {
    pub status: lit::Skipped,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeMcpContinuationStatusFailed {
    pub status: lit::Failed2,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeMcpFailure {
    #[serde(rename = "_tag")]
    pub tag: lit::WorktreeMcpFailure,
    pub code: WorktreeMcpFailureCode,
    pub message: String,
}

string_enum! {
pub enum WorktreeMcpFailureCode {
CapabilityDenied = "capability_denied",
ThreadNotFound = "thread_not_found",
ProjectNotFound = "project_not_found",
AlreadyInWorktree = "already_in_worktree",
HandoffInProgress = "handoff_in_progress",
InvalidRequest = "invalid_request",
OperationFailed = "operation_failed",
ThreadCredentialRequired = "thread_credential_required",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeMcpHandoffInput {
    #[serde(deserialize_with = "de_string")]
    pub branch: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub base_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_from_origin: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_setup_script: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub continuation_prompt: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeMcpHandoffResult {
    #[serde(deserialize_with = "de_string_2")]
    pub worktree_path: String,
    #[serde(deserialize_with = "de_string")]
    pub branch: String,
    #[serde(deserialize_with = "de_string")]
    pub base_ref: String,
    pub started_from_origin: bool,
    pub setup_script: WorktreeMcpSetupScriptStatus,
    pub continuation: WorktreeMcpContinuationStatus,
    pub note: String,
}

tagged_union! {
pub enum WorktreeMcpSetupScriptStatus: "status" {
Started(WorktreeMcpSetupScriptStatusStarted) = Some("started"),
NoScript(WorktreeMcpSetupScriptStatusNoScript) = Some("no-script"),
Skipped(WorktreeMcpSetupScriptStatusSkipped) = Some("skipped"),
Failed(WorktreeMcpSetupScriptStatusFailed) = Some("failed"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeMcpSetupScriptStatusStarted {
    pub status: lit::Started,
    #[serde(deserialize_with = "de_string_2")]
    pub script_name: String,
    #[serde(deserialize_with = "de_string_2")]
    pub terminal_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeMcpSetupScriptStatusNoScript {
    pub status: lit::NoScript,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeMcpSetupScriptStatusSkipped {
    pub status: lit::Skipped,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeMcpSetupScriptStatusFailed {
    pub status: lit::Failed2,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeMcpStatusResult {
    pub attached: bool,
    #[serde(deserialize_with = "de_option_string_3")]
    pub worktree_path: Option<String>,
    #[serde(deserialize_with = "de_option_string_4")]
    pub branch: Option<String>,
    #[serde(deserialize_with = "de_string_2")]
    pub project_workspace_root: String,
    pub default_start_from_origin: bool,
}

fn check_string(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::TrimAscii, Rule::NonBlank])?;
    Ok(())
}

fn de_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string(&mut value).map_err(D::Error::custom)?;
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
        check::text(x0, &[Rule::Trim, Rule::NonBlank, Rule::Max(120000)])?;
    }
    Ok(())
}

fn de_option_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_2(&mut value).map_err(D::Error::custom)?;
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

fn check_option_string_3(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank])?;
    }
    Ok(())
}

fn de_option_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::required(d)?;
    check_option_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_option_string_4<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::required(d)?;
    check_option_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}
