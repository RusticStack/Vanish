//! Types of `packages/contracts/src/agentSessions.ts`.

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
pub enum AgentSessionSource {
ClaudeAgent = "claudeAgent",
Codex = "codex",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSessionImportInput {
    pub project_id: ProjectId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub expected_workspace_root: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSessionImportProjectChangedError {
    #[serde(rename = "_tag")]
    pub tag: lit::AgentSessionImportProjectChangedError,
    pub project_id: ProjectId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSessionImportProjectNotFoundError {
    #[serde(rename = "_tag")]
    pub tag: lit::AgentSessionImportProjectNotFoundError,
    pub project_id: ProjectId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSessionImportResult {
    #[serde(deserialize_with = "de_u64")]
    pub imported_count: u64,
    #[serde(deserialize_with = "de_u64")]
    pub skipped_count: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSessionImportSource {
    pub provider: AgentSessionSource,
    pub provider_instance_id: ProviderInstanceId,
    #[serde(deserialize_with = "de_string")]
    pub provider_session_id: String,
    #[serde(deserialize_with = "de_string")]
    pub file_path: String,
    #[serde(deserialize_with = "de_u64")]
    pub size: u64,
    #[serde(deserialize_with = "de::required", serialize_with = "json::numbers")]
    pub mtime_ms: Option<f64>,
    #[serde(serialize_with = "json::numbers")]
    pub device: f64,
    #[serde(deserialize_with = "de::required")]
    pub inode: Option<AgentSessionImportSourceInode>,
    #[serde(deserialize_with = "de::required", serialize_with = "json::numbers")]
    pub birthtime_ms: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum AgentSessionImportSourceInode {
    Text(String),
    Number(#[serde(serialize_with = "json::numbers")] f64),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSessionProjectCandidate {
    #[serde(deserialize_with = "de_string")]
    pub path: String,
    #[serde(deserialize_with = "de_string")]
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<ProjectId>,
    pub sources: Vec<AgentSessionSource>,
    #[serde(deserialize_with = "de_u64")]
    pub thread_count: u64,
    #[serde(deserialize_with = "de::required")]
    pub last_active_at: Option<String>,
    pub already_imported: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub git: Option<Option<AgentSessionProjectGit>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSessionProjectGit {
    #[serde(deserialize_with = "de::required")]
    pub remote_key: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub repository: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSessionScanError {
    #[serde(rename = "_tag")]
    pub tag: lit::AgentSessionScanError,
    pub operation: AgentSessionScanErrorOperation,
    pub cause: Value,
}

string_enum! {
pub enum AgentSessionScanErrorOperation {
ReadSettings = "read-settings",
ReadProjects = "read-projects",
}
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct AgentSessionScanInput {}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSessionScanResult {
    pub candidates: Vec<AgentSessionProjectCandidate>,
    pub scanned_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub truncated: Option<bool>,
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

fn check_u64(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(0.0)])?;
    Ok(())
}

fn de_u64<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64(&mut value).map_err(D::Error::custom)?;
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
