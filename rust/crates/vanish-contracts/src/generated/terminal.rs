//! Types of `packages/contracts/src/terminal.ts`.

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
pub enum TerminalSessionStatus {
Starting = "starting",
Running = "running",
Exited = "exited",
Error = "error",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalAttachInput {
    #[serde(deserialize_with = "de_string")]
    pub thread_id: String,
    #[serde(deserialize_with = "de_string_2")]
    pub terminal_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_snapshot_sequence_state: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub max_history_bytes: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub after_sequence: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub session_generation: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub cwd: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_string"
    )]
    pub worktree_path: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub cols: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_3"
    )]
    pub rows: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_index_map_string_string"
    )]
    pub env: Option<IndexMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_on_settle: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restart_if_not_running: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume: Option<bool>,
}

tagged_union! {
pub enum TerminalAttachStreamEvent: "type" {
Snapshot(Box<TerminalAttachStreamEventSnapshot>) = Some("snapshot"),
Output(TerminalAttachStreamEventOutput) = Some("output"),
Exited(TerminalAttachStreamEventExited) = Some("exited"),
Closed(TerminalAttachStreamEventClosed) = Some("closed"),
Error(TerminalAttachStreamEventError) = Some("error"),
Cleared(TerminalAttachStreamEventCleared) = Some("cleared"),
Restarted(Box<TerminalAttachStreamEventRestarted>) = Some("restarted"),
Activity(TerminalAttachStreamEventActivity) = Some("activity"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalAttachStreamEventSnapshot {
    pub r#type: lit::Snapshot,
    pub snapshot: TerminalSessionSnapshot,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalSessionSnapshot {
    #[serde(deserialize_with = "de_string_3")]
    pub thread_id: String,
    #[serde(deserialize_with = "de_string_3")]
    pub terminal_id: String,
    #[serde(deserialize_with = "de_string_3")]
    pub cwd: String,
    #[serde(deserialize_with = "de_option_string_2_2")]
    pub worktree_path: Option<String>,
    pub status: TerminalSessionStatus,
    #[serde(deserialize_with = "de_option_u64_4")]
    pub pid: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_conditional_writes: Option<bool>,
    pub history: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_5"
    )]
    pub history_sequence_state: Option<u64>,
    #[serde(deserialize_with = "de_option_i64")]
    pub exit_code: Option<i64>,
    #[serde(deserialize_with = "de_option_i64")]
    pub exit_signal: Option<i64>,
    #[serde(deserialize_with = "de_string_4")]
    pub label: String,
    pub updated_at: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub sequence: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub session_generation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub incremental: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub cols: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_3"
    )]
    pub rows: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_3"
    )]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalAttachStreamEventOutput {
    #[serde(deserialize_with = "de_string_3")]
    pub thread_id: String,
    #[serde(deserialize_with = "de_string_3")]
    pub terminal_id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub sequence: Option<u64>,
    pub r#type: lit::Output,
    pub data: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalAttachStreamEventExited {
    #[serde(deserialize_with = "de_string_3")]
    pub thread_id: String,
    #[serde(deserialize_with = "de_string_3")]
    pub terminal_id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub sequence: Option<u64>,
    pub r#type: lit::Exited,
    #[serde(deserialize_with = "de_option_i64")]
    pub exit_code: Option<i64>,
    #[serde(deserialize_with = "de_option_i64")]
    pub exit_signal: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalAttachStreamEventClosed {
    #[serde(deserialize_with = "de_string_3")]
    pub thread_id: String,
    #[serde(deserialize_with = "de_string_3")]
    pub terminal_id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub sequence: Option<u64>,
    pub r#type: lit::Closed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalAttachStreamEventError {
    #[serde(deserialize_with = "de_string_3")]
    pub thread_id: String,
    #[serde(deserialize_with = "de_string_3")]
    pub terminal_id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub sequence: Option<u64>,
    pub r#type: lit::Error,
    #[serde(deserialize_with = "de_string_3")]
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalAttachStreamEventCleared {
    #[serde(deserialize_with = "de_string_3")]
    pub thread_id: String,
    #[serde(deserialize_with = "de_string_3")]
    pub terminal_id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub sequence: Option<u64>,
    pub r#type: lit::Cleared,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub pending_control_sequence: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalAttachStreamEventRestarted {
    #[serde(deserialize_with = "de_string_3")]
    pub thread_id: String,
    #[serde(deserialize_with = "de_string_3")]
    pub terminal_id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub sequence: Option<u64>,
    pub r#type: lit::Restarted,
    pub snapshot: TerminalSessionSnapshot,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalAttachStreamEventActivity {
    #[serde(deserialize_with = "de_string_3")]
    pub thread_id: String,
    #[serde(deserialize_with = "de_string_3")]
    pub terminal_id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub sequence: Option<u64>,
    pub r#type: lit::Activity,
    pub has_running_subprocess: bool,
    #[serde(deserialize_with = "de_string_4")]
    pub label: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub cols: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_3"
    )]
    pub rows: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalClearInput {
    #[serde(deserialize_with = "de_string")]
    pub thread_id: String,
    #[serde(deserialize_with = "de_string_2")]
    pub terminal_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalCloseInput {
    #[serde(deserialize_with = "de_string")]
    pub thread_id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub terminal_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delete_history: Option<bool>,
}

tagged_union! {
pub enum TerminalCwdError: "_tag" {
TerminalCwdNotFoundError(TerminalCwdNotFoundError) = Some("TerminalCwdNotFoundError"),
TerminalCwdNotDirectoryError(TerminalCwdNotDirectoryError) = Some("TerminalCwdNotDirectoryError"),
TerminalCwdStatError(TerminalCwdStatError) = Some("TerminalCwdStatError"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalCwdNotFoundError {
    #[serde(rename = "_tag")]
    pub tag: lit::TerminalCwdNotFoundError,
    pub cwd: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalCwdNotDirectoryError {
    #[serde(rename = "_tag")]
    pub tag: lit::TerminalCwdNotDirectoryError,
    pub cwd: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalCwdStatError {
    #[serde(rename = "_tag")]
    pub tag: lit::TerminalCwdStatError,
    pub cwd: String,
    pub cause: Value,
}

tagged_union! {
pub enum TerminalError: "_tag" {
TerminalCwdError(TerminalCwdError) = Some("TerminalCwdNotFoundError") | Some("TerminalCwdNotDirectoryError") | Some("TerminalCwdStatError"),
TerminalHistoryError(TerminalHistoryError) = Some("TerminalHistoryError"),
TerminalSessionLookupError(TerminalSessionLookupError) = Some("TerminalSessionLookupError"),
TerminalProviderInstanceNotFoundError(TerminalProviderInstanceNotFoundError) = Some("TerminalProviderInstanceNotFoundError"),
TerminalProviderEnvironmentError(TerminalProviderEnvironmentError) = Some("TerminalProviderEnvironmentError"),
TerminalNotRunningError(TerminalNotRunningError) = Some("TerminalNotRunningError"),
TerminalProcessChangedError(TerminalProcessChangedError) = Some("TerminalProcessChangedError"),
TerminalWriteError(TerminalWriteError) = Some("TerminalWriteError"),
TerminalResizeError(TerminalResizeError) = Some("TerminalResizeError"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalHistoryError {
    #[serde(rename = "_tag")]
    pub tag: lit::TerminalHistoryError,
    pub operation: TerminalHistoryErrorOperation,
    pub thread_id: String,
    pub terminal_id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub cause: Option<Value>,
}

string_enum! {
pub enum TerminalHistoryErrorOperation {
Read = "read",
Truncate = "truncate",
Migrate = "migrate",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalSessionLookupError {
    #[serde(rename = "_tag")]
    pub tag: lit::TerminalSessionLookupError,
    pub thread_id: String,
    pub terminal_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalProviderInstanceNotFoundError {
    #[serde(rename = "_tag")]
    pub tag: lit::TerminalProviderInstanceNotFoundError,
    pub provider_instance_id: ProviderInstanceId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalProviderEnvironmentError {
    #[serde(rename = "_tag")]
    pub tag: lit::TerminalProviderEnvironmentError,
    pub provider_instance_id: ProviderInstanceId,
    pub cause: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalNotRunningError {
    #[serde(rename = "_tag")]
    pub tag: lit::TerminalNotRunningError,
    pub thread_id: String,
    pub terminal_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalProcessChangedError {
    #[serde(rename = "_tag")]
    pub tag: lit::TerminalProcessChangedError,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalWriteError {
    #[serde(rename = "_tag")]
    pub tag: lit::TerminalWriteError,
    pub thread_id: String,
    pub terminal_id: String,
    #[serde(serialize_with = "json::numbers")]
    pub terminal_pid: f64,
    pub cause: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalResizeError {
    #[serde(rename = "_tag")]
    pub tag: lit::TerminalResizeError,
    pub thread_id: String,
    pub terminal_id: String,
    #[serde(serialize_with = "json::numbers")]
    pub terminal_pid: f64,
    #[serde(deserialize_with = "de_u64")]
    pub cols: u64,
    #[serde(deserialize_with = "de_u64_2")]
    pub rows: u64,
    pub cause: Value,
}

tagged_union! {
pub enum TerminalEvent: "type" {
Started(Box<TerminalEventStarted>) = Some("started"),
Output(TerminalAttachStreamEventOutput) = Some("output"),
Exited(TerminalAttachStreamEventExited) = Some("exited"),
Closed(TerminalAttachStreamEventClosed) = Some("closed"),
Error(TerminalAttachStreamEventError) = Some("error"),
Cleared(TerminalAttachStreamEventCleared) = Some("cleared"),
Restarted(Box<TerminalAttachStreamEventRestarted>) = Some("restarted"),
Activity(TerminalAttachStreamEventActivity) = Some("activity"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalEventStarted {
    #[serde(deserialize_with = "de_string_3")]
    pub thread_id: String,
    #[serde(deserialize_with = "de_string_3")]
    pub terminal_id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub sequence: Option<u64>,
    pub r#type: lit::Started,
    pub snapshot: TerminalSessionSnapshot,
}

tagged_union! {
pub enum TerminalMetadataStreamEvent: "type" {
Snapshot(TerminalMetadataStreamEventSnapshot) = Some("snapshot"),
Upsert(Box<TerminalMetadataStreamEventUpsert>) = Some("upsert"),
Remove(TerminalMetadataStreamEventRemove) = Some("remove"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalMetadataStreamEventSnapshot {
    pub r#type: lit::Snapshot,
    pub terminals: Vec<TerminalSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manager_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalSummary {
    #[serde(deserialize_with = "de_string_3")]
    pub thread_id: String,
    #[serde(deserialize_with = "de_string_3")]
    pub terminal_id: String,
    #[serde(deserialize_with = "de_string_3")]
    pub cwd: String,
    #[serde(deserialize_with = "de_option_string_2_2")]
    pub worktree_path: Option<String>,
    pub status: TerminalSessionStatus,
    #[serde(deserialize_with = "de_option_u64_4")]
    pub pid: Option<u64>,
    #[serde(deserialize_with = "de_option_i64")]
    pub exit_code: Option<i64>,
    #[serde(deserialize_with = "de_option_i64")]
    pub exit_signal: Option<i64>,
    pub has_running_subprocess: bool,
    #[serde(deserialize_with = "de_string_4")]
    pub label: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalMetadataStreamEventUpsert {
    pub r#type: lit::Upsert,
    pub terminal: TerminalSummary,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalMetadataStreamEventRemove {
    pub r#type: lit::Remove,
    #[serde(deserialize_with = "de_string_3")]
    pub thread_id: String,
    #[serde(deserialize_with = "de_string_3")]
    pub terminal_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalObserveInput {
    #[serde(deserialize_with = "de_string")]
    pub thread_id: String,
    #[serde(deserialize_with = "de_string_2")]
    pub terminal_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_snapshot_sequence_state: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub max_history_bytes: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub after_sequence: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub session_generation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalOpenInput {
    #[serde(deserialize_with = "de_string")]
    pub thread_id: String,
    #[serde(deserialize_with = "de_string_2")]
    pub terminal_id: String,
    #[serde(deserialize_with = "de_string_5")]
    pub cwd: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_string"
    )]
    pub worktree_path: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub cols: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_3"
    )]
    pub rows: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_index_map_string_string"
    )]
    pub env: Option<IndexMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_on_settle: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalResizeInput {
    #[serde(deserialize_with = "de_string")]
    pub thread_id: String,
    #[serde(deserialize_with = "de_string_2")]
    pub terminal_id: String,
    #[serde(deserialize_with = "de_u64")]
    pub cols: u64,
    #[serde(deserialize_with = "de_u64_2")]
    pub rows: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalThreadInput {
    #[serde(deserialize_with = "de_string")]
    pub thread_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self")]
#[serde(rename_all = "camelCase")]
pub struct TerminalWriteInput {
    #[serde(deserialize_with = "de_string")]
    pub thread_id: String,
    #[serde(deserialize_with = "de_string_2")]
    pub terminal_id: String,
    #[serde(deserialize_with = "de_string_6")]
    pub data: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub bracketed_paste: Option<TerminalWriteInputBracketedPaste>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub plain_write: Option<TerminalWriteInputBracketedPaste>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub binary: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub reply: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_4_2"
    )]
    pub expected_pid: Option<u64>,
}
checked!(TerminalWriteInput, check_terminal_write_input);

string_enum! {
pub enum TerminalWriteInputBracketedPaste {
Start = "start",
Continue = "continue",
End = "end",
Abort = "abort",
}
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
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(128)])?;
    Ok(())
}

fn de_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_2(&mut value).map_err(D::Error::custom)?;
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

fn check_option_string(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank, Rule::Max(128)])?;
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
        check::text(x0, &[Rule::NonBlank])?;
    }
    Ok(())
}

fn de_option_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_option_string(v: &mut Option<Option<String>>) -> check::Checked {
    if let Some(x0) = v.as_mut()
        && let Some(x1) = x0.as_mut()
    {
        check::text(x1, &[Rule::NonBlank])?;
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

fn check_option_u64_2(v: &mut Option<u64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::SafeInt, Rule::Ge(1.0), Rule::Le(1000.0)])?;
    }
    Ok(())
}

fn de_option_u64_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = <Option<u64>>::deserialize(d)?;
    check_option_u64_2(&mut value).map_err(D::Error::custom)?;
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
        check::retain_keys(
            x0,
            &[Rule::Pattern("^[A-Za-z_][A-Za-z0-9_]*$"), Rule::Max(128)],
        );
        for x1 in x0.values_mut() {
            check::text(x1, &[Rule::Max(8192)])?;
        }
        check::max_items(x0.len(), 128)?;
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

fn check_string_3(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Min(1)])?;
    Ok(())
}

fn de_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_option_string_2_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::required(d)?;
    check_option_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_u64_4(v: &mut Option<u64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::SafeInt, Rule::Gt(0.0)])?;
    }
    Ok(())
}

fn de_option_u64_4<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = de::required(d)?;
    check_option_u64_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_u64_5(v: &mut Option<u64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::SafeInt, Rule::Ge(1.0), Rule::Le(450558.0)])?;
    }
    Ok(())
}

fn de_option_u64_5<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = <Option<u64>>::deserialize(d)?;
    check_option_u64_5(&mut value).map_err(D::Error::custom)?;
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

fn check_string_4(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Max(128)])?;
    Ok(())
}

fn de_string_4<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_3(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Min(1)])?;
    }
    Ok(())
}

fn de_option_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_u64(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(1.0), Rule::Le(1000.0)])?;
    Ok(())
}

fn de_u64<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_u64_2(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(1.0), Rule::Le(500.0)])?;
    Ok(())
}

fn de_u64_2<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_5(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::NonBlank])?;
    Ok(())
}

fn de_string_5<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_5(&mut value).map_err(D::Error::custom)?;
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

fn de_option_u64_4_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = de::some(d)?;
    check_option_u64_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_terminal_write_input(v: &TerminalWriteInput) -> check::Checked {
    custom::plain_write(v.plain_write.as_ref(), &v.data)?;
    Ok(())
}
