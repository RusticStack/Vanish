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
pub enum VcsDriverKind {
Git = "git",
Jj = "jj",
Unknown = "unknown",
}
}

string_enum! {
pub enum VcsProcessExitFailureKind {
Authentication = "authentication",
NotFound = "not-found",
RateLimited = "rate-limited",
CommandFailed = "command-failed",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct VcsCheckpointStorageError {
    #[serde(rename = "_tag")]
    pub tag: lit::VcsCheckpointStorageError,
    pub operation: String,
    pub cwd: String,
    pub stage: VcsCheckpointStorageErrorStage,
    pub cause: Value,
}

string_enum! {
pub enum VcsCheckpointStorageErrorStage {
Isolate = "isolate",
Publish = "publish",
}
}

tagged_union! {
pub enum VcsError: "_tag" {
VcsCheckpointStorageError(VcsCheckpointStorageError) = Some("VcsCheckpointStorageError"),
VcsProcessSpawnError(VcsProcessSpawnError) = Some("VcsProcessSpawnError"),
VcsProcessExitError(VcsProcessExitError) = Some("VcsProcessExitError"),
VcsProcessTimeoutError(VcsProcessTimeoutError) = Some("VcsProcessTimeoutError"),
VcsProcessStdinWriteError(VcsProcessStdinWriteError) = Some("VcsProcessStdinWriteError"),
VcsProcessOutputReadError(VcsProcessOutputReadError) = Some("VcsProcessOutputReadError"),
VcsProcessOutputLimitError(VcsProcessOutputLimitError) = Some("VcsProcessOutputLimitError"),
VcsProcessMissingExitCodeError(VcsProcessMissingExitCodeError) = Some("VcsProcessMissingExitCodeError"),
VcsRepositoryDetectionError(VcsRepositoryDetectionError) = Some("VcsRepositoryDetectionError"),
VcsUnsupportedOperationError(VcsUnsupportedOperationError) = Some("VcsUnsupportedOperationError"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct VcsProcessSpawnError {
    #[serde(rename = "_tag")]
    pub tag: lit::VcsProcessSpawnError,
    pub operation: String,
    pub command: String,
    pub cwd: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub argument_count: Option<u64>,
    pub cause: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct VcsProcessExitError {
    #[serde(rename = "_tag")]
    pub tag: lit::VcsProcessExitError,
    pub operation: String,
    pub command: String,
    pub cwd: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub argument_count: Option<u64>,
    #[serde(serialize_with = "json::numbers")]
    pub exit_code: f64,
    pub detail: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_kind: Option<VcsProcessExitFailureKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retryable: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub stderr_length: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stderr_truncated: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct VcsProcessTimeoutError {
    #[serde(rename = "_tag")]
    pub tag: lit::VcsProcessTimeoutError,
    pub operation: String,
    pub command: String,
    pub cwd: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub argument_count: Option<u64>,
    #[serde(serialize_with = "json::numbers")]
    pub timeout_ms: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct VcsProcessStdinWriteError {
    #[serde(rename = "_tag")]
    pub tag: lit::VcsProcessStdinWriteError,
    pub operation: String,
    pub command: String,
    pub cwd: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub argument_count: Option<u64>,
    #[serde(deserialize_with = "de_u64")]
    pub stdin_bytes: u64,
    pub cause: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct VcsProcessOutputReadError {
    #[serde(rename = "_tag")]
    pub tag: lit::VcsProcessOutputReadError,
    pub operation: String,
    pub command: String,
    pub cwd: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub argument_count: Option<u64>,
    pub stream: VcsProcessOutputReadErrorStream,
    pub cause: Value,
}

string_enum! {
pub enum VcsProcessOutputReadErrorStream {
Stdout = "stdout",
Stderr = "stderr",
ExitCode = "exitCode",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct VcsProcessOutputLimitError {
    #[serde(rename = "_tag")]
    pub tag: lit::VcsProcessOutputLimitError,
    pub operation: String,
    pub command: String,
    pub cwd: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub argument_count: Option<u64>,
    pub stream: GitActionProgressStream,
    #[serde(deserialize_with = "de_u64")]
    pub max_bytes: u64,
    #[serde(deserialize_with = "de_u64")]
    pub observed_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct VcsProcessMissingExitCodeError {
    #[serde(rename = "_tag")]
    pub tag: lit::VcsProcessMissingExitCodeError,
    pub operation: String,
    pub command: String,
    pub cwd: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub argument_count: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct VcsRepositoryDetectionError {
    #[serde(rename = "_tag")]
    pub tag: lit::VcsRepositoryDetectionError,
    pub operation: String,
    pub cwd: String,
    pub detail: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub cause: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct VcsUnsupportedOperationError {
    #[serde(rename = "_tag")]
    pub tag: lit::VcsUnsupportedOperationError,
    pub operation: String,
    pub kind: VcsDriverKind,
    pub detail: String,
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

fn check_u64(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(0.0)])?;
    Ok(())
}

fn de_u64<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}
