//! Types of `packages/contracts/src/previewAutomation.ts`.

use crate::check::{self, Rule};
use crate::custom;
use crate::de;
use crate::json;
use crate::lit;
#[allow(unused_imports)]
use crate::*;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

string_enum! {
pub enum PreviewAutomationColorScheme {
System = "system",
Light = "light",
Dark = "dark",
}
}

string_enum! {
pub enum PreviewAutomationControlReason {
AgentMismatch = "agentMismatch",
UnclaimedTab = "unclaimedTab",
HumanControl = "humanControl",
TabRequired = "tabRequired",
Closed = "closed",
Interrupted = "interrupted",
DialogPending = "dialogPending",
TabLimit = "tabLimit",
}
}

string_enum! {
pub enum PreviewAutomationOperation {
Status = "status",
Open = "open",
Navigate = "navigate",
Snapshot = "snapshot",
Click = "click",
Type = "type",
Press = "press",
Scroll = "scroll",
Evaluate = "evaluate",
WaitFor = "waitFor",
RecordingStart = "recordingStart",
RecordingStop = "recordingStop",
Resize = "resize",
SetColorScheme = "setColorScheme",
Dialog = "dialog",
Close = "close",
Upload = "upload",
Hover = "hover",
Select = "select",
Drag = "drag",
}
}

string_enum! {
pub enum PreviewAutomationSnapshotStage {
Metrics = "metrics",
Frames = "frames",
PageState = "page state",
Screenshot = "screenshot",
AccessibilityTree = "accessibility tree",
}
}

string_enum! {
pub enum PreviewAutomationTabOwner {
Agent = "agent",
Human = "human",
Unclaimed = "unclaimed",
}
}

tagged_union! {
pub enum BrowserNavigationTarget: "kind" {
Url(BrowserNavigationTargetUrl) = Some("url"),
EnvironmentPort(BrowserNavigationTargetEnvironmentPort) = Some("environment-port"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserNavigationTargetUrl {
    pub kind: lit::Url,
    #[serde(deserialize_with = "de_string")]
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserNavigationTargetEnvironmentPort {
    pub kind: lit::EnvironmentPort,
    #[serde(deserialize_with = "de_u64")]
    pub port: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol: Option<BrowserNavigationTargetEnvironmentPortProtocol>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

string_enum! {
pub enum BrowserNavigationTargetEnvironmentPortProtocol {
Http = "http",
Https = "https",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpCapabilityUnavailableError {
    #[serde(rename = "_tag")]
    pub tag: lit::McpCapabilityUnavailableError,
    #[serde(deserialize_with = "de_string_2")]
    pub capability: String,
    pub environment_id: EnvironmentId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<ThreadId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub provider_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationActInput {
    pub action: PreviewAutomationActInputAction,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub tab_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub locator: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub selector: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "json::numbers"
    )]
    pub x: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "json::numbers"
    )]
    pub y: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub button: Option<PreviewAutomationActInputButton>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_i64"
    )]
    pub click_count: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clear: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub values: Option<Vec<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub source: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paths: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modifiers: Option<Vec<PreviewAutomationActInputModifiersItem>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "json::numbers"
    )]
    pub delta_x: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "json::numbers"
    )]
    pub delta_y: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_i64"
    )]
    pub timeout_ms: Option<i64>,
}

string_enum! {
pub enum PreviewAutomationActInputAction {
Click = "click",
Type = "type",
Hover = "hover",
Select = "select",
Drag = "drag",
Upload = "upload",
Press = "press",
Scroll = "scroll",
}
}

string_enum! {
pub enum PreviewAutomationActInputButton {
Left = "left",
Right = "right",
Middle = "middle",
}
}

string_enum! {
pub enum PreviewAutomationActInputModifiersItem {
Alt = "Alt",
Control = "Control",
Meta = "Meta",
Shift = "Shift",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationActionEvent {
    pub id: String,
    pub action: String,
    pub status: PreviewAutomationActionEventStatus,
    pub started_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

string_enum! {
pub enum PreviewAutomationActionEventStatus {
Running = "running",
Succeeded = "succeeded",
Failed = "failed",
Interrupted = "interrupted",
}
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(remote = "Self")]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationClickInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub tab_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub selector: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub locator: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "json::numbers"
    )]
    pub x: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "json::numbers"
    )]
    pub y: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub timeout_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub button: Option<PreviewAutomationActInputButton>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub click_count: Option<u64>,
}
checked!(
    PreviewAutomationClickInput,
    check_preview_automation_click_input
);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationClientDisconnectedError {
    #[serde(rename = "_tag")]
    pub tag: lit::PreviewAutomationClientDisconnectedError,
    pub operation: PreviewAutomationOperation,
    pub environment_id: EnvironmentId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de_string_2")]
    pub provider_session_id: String,
    pub provider_instance_id: ProviderInstanceId,
    #[serde(deserialize_with = "de_string_2")]
    pub client_id: String,
    #[serde(deserialize_with = "de_string_3")]
    pub connection_id: String,
    #[serde(deserialize_with = "de_string_2")]
    pub request_id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub tab_id: Option<String>,
    #[serde(deserialize_with = "de_u64_2")]
    pub timeout_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationConsoleEntry {
    pub level: String,
    pub text: String,
    pub timestamp: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationControlInterruptedError {
    #[serde(rename = "_tag")]
    pub tag: lit::PreviewAutomationControlInterruptedError,
    pub operation: PreviewAutomationOperation,
    pub environment_id: EnvironmentId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de_string_2")]
    pub provider_session_id: String,
    pub provider_instance_id: ProviderInstanceId,
    #[serde(deserialize_with = "de_string_2")]
    pub client_id: String,
    #[serde(deserialize_with = "de_string_3")]
    pub connection_id: String,
    #[serde(deserialize_with = "de_string_2")]
    pub request_id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub tab_id: Option<String>,
    #[serde(deserialize_with = "de_u64_2")]
    pub timeout_ms: u64,
    #[serde(deserialize_with = "de_string_2")]
    pub remote_tag: String,
    #[serde(deserialize_with = "de_u64_3")]
    pub remote_message_length: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_detail_kind: Option<PreviewAutomationControlInterruptedErrorRemoteDetailKind>,
    pub cause: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<PreviewAutomationControlReason>,
}

string_enum! {
pub enum PreviewAutomationControlInterruptedErrorRemoteDetailKind {
Null = "null",
Array = "array",
Object = "object",
String = "string",
Number = "number",
Boolean = "boolean",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationDialogInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub tab_id: Option<String>,
    pub accept: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_challenge_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationDragInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub tab_id: Option<String>,
    #[serde(deserialize_with = "de_string_2")]
    pub source: String,
    #[serde(deserialize_with = "de_string_2")]
    pub target: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub timeout_ms: Option<u64>,
}

tagged_union! {
pub enum PreviewAutomationError: "_tag" {
PreviewAutomationRecordingTransferError(PreviewAutomationRecordingTransferError) = Some("PreviewAutomationRecordingTransferError"),
PreviewAutomationRecordingDesktopUpdateRequiredError(PreviewAutomationRecordingDesktopUpdateRequiredError) = Some("PreviewAutomationRecordingDesktopUpdateRequiredError"),
PreviewAutomationRecordingTooLargeError(PreviewAutomationRecordingTooLargeError) = Some("PreviewAutomationRecordingTooLargeError"),
PreviewAutomationRecordingDeadlineExpiredError(PreviewAutomationRecordingDeadlineExpiredError) = Some("PreviewAutomationRecordingDeadlineExpiredError"),
PreviewAutomationUnavailableError(PreviewAutomationUnavailableError) = Some("PreviewAutomationUnavailableError"),
PreviewAutomationNoAvailableHostError(Box<PreviewAutomationNoAvailableHostError>) = Some("PreviewAutomationNoAvailableHostError"),
PreviewAutomationUnsupportedClientError(Box<PreviewAutomationUnsupportedClientError>) = Some("PreviewAutomationUnsupportedClientError"),
PreviewAutomationTabNotFoundError(Box<PreviewAutomationTabNotFoundError>) = Some("PreviewAutomationTabNotFoundError"),
PreviewAutomationTimeoutError(Box<PreviewAutomationTimeoutError>) = Some("PreviewAutomationTimeoutError"),
PreviewAutomationControlInterruptedError(Box<PreviewAutomationControlInterruptedError>) = Some("PreviewAutomationControlInterruptedError"),
PreviewAutomationExecutionError(Box<PreviewAutomationExecutionError>) = Some("PreviewAutomationExecutionError"),
PreviewAutomationInvalidSelectorError(Box<PreviewAutomationInvalidSelectorError>) = Some("PreviewAutomationInvalidSelectorError"),
PreviewAutomationTargetNotEditableError(Box<PreviewAutomationTargetNotEditableError>) = Some("PreviewAutomationTargetNotEditableError"),
PreviewAutomationResultTooLargeError(Box<PreviewAutomationResultTooLargeError>) = Some("PreviewAutomationResultTooLargeError"),
PreviewAutomationClientDisconnectedError(Box<PreviewAutomationClientDisconnectedError>) = Some("PreviewAutomationClientDisconnectedError"),
PreviewAutomationRequestQueueClosedError(Box<PreviewAutomationRequestQueueClosedError>) = Some("PreviewAutomationRequestQueueClosedError"),
PreviewAutomationRemoteUnavailableError(Box<PreviewAutomationRemoteUnavailableError>) = Some("PreviewAutomationRemoteUnavailableError"),
PreviewAutomationMalformedResponseError(Box<PreviewAutomationMalformedResponseError>) = Some("PreviewAutomationMalformedResponseError"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationRecordingTransferError {
    #[serde(rename = "_tag")]
    pub tag: lit::PreviewAutomationRecordingTransferError,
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
pub struct PreviewAutomationRecordingDesktopUpdateRequiredError {
    #[serde(rename = "_tag")]
    pub tag: lit::PreviewAutomationRecordingDesktopUpdateRequiredError,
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
pub struct PreviewAutomationRecordingTooLargeError {
    #[serde(rename = "_tag")]
    pub tag: lit::PreviewAutomationRecordingTooLargeError,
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
pub struct PreviewAutomationRecordingDeadlineExpiredError {
    #[serde(rename = "_tag")]
    pub tag: lit::PreviewAutomationRecordingDeadlineExpiredError,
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
pub struct PreviewAutomationUnavailableError {
    #[serde(rename = "_tag")]
    pub tag: lit::PreviewAutomationUnavailableError,
    pub capability: lit::Preview,
    pub environment_id: EnvironmentId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<ThreadId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub provider_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationNoAvailableHostError {
    #[serde(rename = "_tag")]
    pub tag: lit::PreviewAutomationNoAvailableHostError,
    pub operation: PreviewAutomationOperation,
    pub environment_id: EnvironmentId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de_string_2")]
    pub provider_session_id: String,
    pub provider_instance_id: ProviderInstanceId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub client_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_3"
    )]
    pub connection_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub request_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub tab_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_3"
    )]
    pub timeout_ms: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub remote_tag: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_4"
    )]
    pub remote_message_length: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_detail_kind: Option<PreviewAutomationControlInterruptedErrorRemoteDetailKind>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub cause: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationUnsupportedClientError {
    #[serde(rename = "_tag")]
    pub tag: lit::PreviewAutomationUnsupportedClientError,
    pub operation: PreviewAutomationOperation,
    pub environment_id: EnvironmentId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de_string_2")]
    pub provider_session_id: String,
    pub provider_instance_id: ProviderInstanceId,
    #[serde(deserialize_with = "de_string_2")]
    pub client_id: String,
    #[serde(deserialize_with = "de_string_3")]
    pub connection_id: String,
    #[serde(deserialize_with = "de_string_2")]
    pub request_id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub tab_id: Option<String>,
    #[serde(deserialize_with = "de_u64_2")]
    pub timeout_ms: u64,
    #[serde(deserialize_with = "de_string_2")]
    pub remote_tag: String,
    #[serde(deserialize_with = "de_u64_3")]
    pub remote_message_length: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_detail_kind: Option<PreviewAutomationControlInterruptedErrorRemoteDetailKind>,
    pub cause: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationTabNotFoundError {
    #[serde(rename = "_tag")]
    pub tag: lit::PreviewAutomationTabNotFoundError,
    pub operation: PreviewAutomationOperation,
    pub environment_id: EnvironmentId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de_string_2")]
    pub provider_session_id: String,
    pub provider_instance_id: ProviderInstanceId,
    #[serde(deserialize_with = "de_string_2")]
    pub client_id: String,
    #[serde(deserialize_with = "de_string_3")]
    pub connection_id: String,
    #[serde(deserialize_with = "de_string_2")]
    pub request_id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub tab_id: Option<String>,
    #[serde(deserialize_with = "de_u64_2")]
    pub timeout_ms: u64,
    #[serde(deserialize_with = "de_string_2")]
    pub remote_tag: String,
    #[serde(deserialize_with = "de_u64_3")]
    pub remote_message_length: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_detail_kind: Option<PreviewAutomationControlInterruptedErrorRemoteDetailKind>,
    pub cause: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationTimeoutError {
    #[serde(rename = "_tag")]
    pub tag: lit::PreviewAutomationTimeoutError,
    pub operation: PreviewAutomationOperation,
    pub environment_id: EnvironmentId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de_string_2")]
    pub provider_session_id: String,
    pub provider_instance_id: ProviderInstanceId,
    #[serde(deserialize_with = "de_string_2")]
    pub client_id: String,
    #[serde(deserialize_with = "de_string_3")]
    pub connection_id: String,
    #[serde(deserialize_with = "de_string_2")]
    pub request_id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub tab_id: Option<String>,
    #[serde(deserialize_with = "de_u64_2")]
    pub timeout_ms: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub remote_tag: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_4"
    )]
    pub remote_message_length: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_detail_kind: Option<PreviewAutomationControlInterruptedErrorRemoteDetailKind>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub cause: Option<Value>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_preview_automation_snapshot_s"
    )]
    pub pending_stages: Option<Vec<PreviewAutomationSnapshotStage>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationExecutionError {
    #[serde(rename = "_tag")]
    pub tag: lit::PreviewAutomationExecutionError,
    pub operation: PreviewAutomationOperation,
    pub environment_id: EnvironmentId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de_string_2")]
    pub provider_session_id: String,
    pub provider_instance_id: ProviderInstanceId,
    #[serde(deserialize_with = "de_string_2")]
    pub client_id: String,
    #[serde(deserialize_with = "de_string_3")]
    pub connection_id: String,
    #[serde(deserialize_with = "de_string_2")]
    pub request_id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub tab_id: Option<String>,
    #[serde(deserialize_with = "de_u64_2")]
    pub timeout_ms: u64,
    #[serde(deserialize_with = "de_string_2")]
    pub remote_tag: String,
    #[serde(deserialize_with = "de_u64_3")]
    pub remote_message_length: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_detail_kind: Option<PreviewAutomationControlInterruptedErrorRemoteDetailKind>,
    pub cause: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationInvalidSelectorError {
    #[serde(rename = "_tag")]
    pub tag: lit::PreviewAutomationInvalidSelectorError,
    pub operation: PreviewAutomationOperation,
    pub environment_id: EnvironmentId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de_string_2")]
    pub provider_session_id: String,
    pub provider_instance_id: ProviderInstanceId,
    #[serde(deserialize_with = "de_string_2")]
    pub client_id: String,
    #[serde(deserialize_with = "de_string_3")]
    pub connection_id: String,
    #[serde(deserialize_with = "de_string_2")]
    pub request_id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub tab_id: Option<String>,
    #[serde(deserialize_with = "de_u64_2")]
    pub timeout_ms: u64,
    #[serde(deserialize_with = "de_string_2")]
    pub remote_tag: String,
    #[serde(deserialize_with = "de_u64_3")]
    pub remote_message_length: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_detail_kind: Option<PreviewAutomationControlInterruptedErrorRemoteDetailKind>,
    pub cause: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selector_kind: Option<PreviewAutomationInvalidSelectorErrorSelectorKind>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_4"
    )]
    pub selector_length: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_ref: Option<bool>,
}

string_enum! {
pub enum PreviewAutomationInvalidSelectorErrorSelectorKind {
Locator = "locator",
Selector = "selector",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationTargetNotEditableError {
    #[serde(rename = "_tag")]
    pub tag: lit::PreviewAutomationTargetNotEditableError,
    pub operation: PreviewAutomationOperation,
    pub environment_id: EnvironmentId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de_string_2")]
    pub provider_session_id: String,
    pub provider_instance_id: ProviderInstanceId,
    #[serde(deserialize_with = "de_string_2")]
    pub client_id: String,
    #[serde(deserialize_with = "de_string_3")]
    pub connection_id: String,
    #[serde(deserialize_with = "de_string_2")]
    pub request_id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub tab_id: Option<String>,
    #[serde(deserialize_with = "de_u64_2")]
    pub timeout_ms: u64,
    #[serde(deserialize_with = "de_string_2")]
    pub remote_tag: String,
    #[serde(deserialize_with = "de_u64_3")]
    pub remote_message_length: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_detail_kind: Option<PreviewAutomationControlInterruptedErrorRemoteDetailKind>,
    pub cause: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selector_kind: Option<PreviewAutomationTargetNotEditableErrorSelectorKind>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_4"
    )]
    pub selector_length: Option<u64>,
}

string_enum! {
pub enum PreviewAutomationTargetNotEditableErrorSelectorKind {
FocusedElement = "focused-element",
Locator = "locator",
Selector = "selector",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationResultTooLargeError {
    #[serde(rename = "_tag")]
    pub tag: lit::PreviewAutomationResultTooLargeError,
    pub operation: PreviewAutomationOperation,
    pub environment_id: EnvironmentId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de_string_2")]
    pub provider_session_id: String,
    pub provider_instance_id: ProviderInstanceId,
    #[serde(deserialize_with = "de_string_2")]
    pub client_id: String,
    #[serde(deserialize_with = "de_string_3")]
    pub connection_id: String,
    #[serde(deserialize_with = "de_string_2")]
    pub request_id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub tab_id: Option<String>,
    #[serde(deserialize_with = "de_u64_2")]
    pub timeout_ms: u64,
    #[serde(deserialize_with = "de_string_2")]
    pub remote_tag: String,
    #[serde(deserialize_with = "de_u64_3")]
    pub remote_message_length: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_detail_kind: Option<PreviewAutomationControlInterruptedErrorRemoteDetailKind>,
    pub cause: Value,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_3"
    )]
    pub maximum_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationRequestQueueClosedError {
    #[serde(rename = "_tag")]
    pub tag: lit::PreviewAutomationRequestQueueClosedError,
    pub operation: PreviewAutomationOperation,
    pub environment_id: EnvironmentId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de_string_2")]
    pub provider_session_id: String,
    pub provider_instance_id: ProviderInstanceId,
    #[serde(deserialize_with = "de_string_2")]
    pub client_id: String,
    #[serde(deserialize_with = "de_string_3")]
    pub connection_id: String,
    #[serde(deserialize_with = "de_string_2")]
    pub request_id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub tab_id: Option<String>,
    #[serde(deserialize_with = "de_u64_2")]
    pub timeout_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationRemoteUnavailableError {
    #[serde(rename = "_tag")]
    pub tag: lit::PreviewAutomationRemoteUnavailableError,
    pub operation: PreviewAutomationOperation,
    pub environment_id: EnvironmentId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de_string_2")]
    pub provider_session_id: String,
    pub provider_instance_id: ProviderInstanceId,
    #[serde(deserialize_with = "de_string_2")]
    pub client_id: String,
    #[serde(deserialize_with = "de_string_3")]
    pub connection_id: String,
    #[serde(deserialize_with = "de_string_2")]
    pub request_id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub tab_id: Option<String>,
    #[serde(deserialize_with = "de_u64_2")]
    pub timeout_ms: u64,
    #[serde(deserialize_with = "de_string_2")]
    pub remote_tag: String,
    #[serde(deserialize_with = "de_u64_3")]
    pub remote_message_length: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_detail_kind: Option<PreviewAutomationControlInterruptedErrorRemoteDetailKind>,
    pub cause: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationMalformedResponseError {
    #[serde(rename = "_tag")]
    pub tag: lit::PreviewAutomationMalformedResponseError,
    pub operation: PreviewAutomationOperation,
    pub environment_id: EnvironmentId,
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de_string_2")]
    pub provider_session_id: String,
    pub provider_instance_id: ProviderInstanceId,
    #[serde(deserialize_with = "de_string_2")]
    pub client_id: String,
    #[serde(deserialize_with = "de_string_3")]
    pub connection_id: String,
    #[serde(deserialize_with = "de_string_2")]
    pub request_id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub tab_id: Option<String>,
    #[serde(deserialize_with = "de_u64_2")]
    pub timeout_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationEvaluateInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub tab_id: Option<String>,
    #[serde(deserialize_with = "de_string_4")]
    pub expression: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub await_promise: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationHost {
    #[serde(deserialize_with = "de_string_5")]
    pub client_id: String,
    pub environment_id: EnvironmentId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supported_operations: Option<Vec<PreviewAutomationOperation>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationHostFocus {
    #[serde(deserialize_with = "de_string_5")]
    pub client_id: String,
    pub environment_id: EnvironmentId,
    #[serde(deserialize_with = "de_string_3")]
    pub connection_id: String,
    pub focused: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_tabs: Option<Vec<PreviewAutomationHostFocusLiveTabsItem>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationHostFocusLiveTabsItem {
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de_string_5")]
    pub tab_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationHostIdentity {
    #[serde(deserialize_with = "de_string_5")]
    pub client_id: String,
    pub environment_id: EnvironmentId,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(remote = "Self")]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationHoverInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub tab_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub selector: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub locator: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "json::numbers"
    )]
    pub x: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "json::numbers"
    )]
    pub y: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub timeout_ms: Option<u64>,
}
checked!(
    PreviewAutomationHoverInput,
    check_preview_automation_hover_input
);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationLoadError {
    pub url: String,
    #[serde(deserialize_with = "de_i64")]
    pub code: i64,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(remote = "Self")]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationNavigateInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub tab_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_4"
    )]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<BrowserNavigationTarget>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub readiness: Option<PreviewAutomationNavigateInputReadiness>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub timeout_ms: Option<u64>,
}
checked!(
    PreviewAutomationNavigateInput,
    check_preview_automation_navigate_input
);

string_enum! {
pub enum PreviewAutomationNavigateInputReadiness {
Load = "load",
DomContentLoaded = "domContentLoaded",
None = "none",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationNetworkEntry {
    pub url: String,
    pub method: String,
    #[serde(deserialize_with = "de::required", serialize_with = "json::numbers")]
    pub status: Option<f64>,
    pub failed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_text: Option<String>,
    pub timestamp: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(remote = "Self")]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationOpenInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub tab_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_4"
    )]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reuse_existing_tab: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_3"
    )]
    pub profile_id: Option<String>,
}
checked!(
    PreviewAutomationOpenInput,
    check_preview_automation_open_input
);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationPressInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub tab_id: Option<String>,
    pub key: PreviewAutomationPressInputKey,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modifiers: Option<Vec<PreviewAutomationActInputModifiersItem>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PreviewAutomationPressInputKey {
    Member0(lit::Empty),
    #[serde(deserialize_with = "de_string_6")]
    Text(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationProfile {
    #[serde(deserialize_with = "de_string_7")]
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub incognito: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationRecordingArtifact {
    pub id: String,
    #[serde(deserialize_with = "de_string_5")]
    pub tab_id: String,
    pub path: String,
    pub mime_type: String,
    #[serde(deserialize_with = "de_i64")]
    pub size_bytes: i64,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationRecordingStatus {
    #[serde(deserialize_with = "de_string_5")]
    pub tab_id: String,
    pub recording: bool,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationRequest {
    #[serde(deserialize_with = "de_string_2")]
    pub request_id: String,
    pub thread_id: ThreadId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub tab_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_id_explicit: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_session_id: Option<String>,
    pub operation: PreviewAutomationOperation,
    pub input: Value,
    #[serde(deserialize_with = "de_u64_2")]
    pub timeout_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self")]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationResizeInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub tab_id: Option<String>,
    pub mode: PreviewAutomationResizeInputMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<PreviewViewportPresetId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_5"
    )]
    pub width: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_5"
    )]
    pub height: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orientation: Option<PreviewAutomationResizeInputOrientation>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub timeout_ms: Option<u64>,
}
checked!(
    PreviewAutomationResizeInput,
    check_preview_automation_resize_input
);

string_enum! {
pub enum PreviewAutomationResizeInputMode {
Fill = "fill",
Freeform = "freeform",
Preset = "preset",
}
}

string_enum! {
pub enum PreviewAutomationResizeInputOrientation {
Portrait = "portrait",
Landscape = "landscape",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationResizeResult {
    #[serde(deserialize_with = "de_string_5")]
    pub tab_id: String,
    pub setting: PreviewViewportSetting,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewport: Option<PreviewRenderedViewportSize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationResponse {
    #[serde(deserialize_with = "de_string_5")]
    pub client_id: String,
    #[serde(deserialize_with = "de_string_3")]
    pub connection_id: String,
    #[serde(deserialize_with = "de_string_2")]
    pub request_id: String,
    pub ok: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<PreviewAutomationResponseError>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationResponseError {
    #[serde(rename = "_tag", deserialize_with = "de_string_2")]
    pub tag: String,
    pub message: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub detail: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(remote = "Self")]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationScrollInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub tab_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "json::numbers"
    )]
    pub delta_x: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "json::numbers"
    )]
    pub delta_y: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub selector: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub locator: Option<String>,
}
checked!(
    PreviewAutomationScrollInput,
    check_preview_automation_scroll_input
);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self")]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationSelectInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub tab_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub selector: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub locator: Option<String>,
    #[serde(deserialize_with = "de_vec_string")]
    pub values: Vec<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub timeout_ms: Option<u64>,
}
checked!(
    PreviewAutomationSelectInput,
    check_preview_automation_select_input
);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationSelectResult {
    pub selected: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationSetColorSchemeInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub tab_id: Option<String>,
    pub color_scheme: PreviewAutomationColorScheme,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationSetColorSchemeResult {
    #[serde(deserialize_with = "de_string_5")]
    pub tab_id: String,
    pub color_scheme: PreviewAutomationColorScheme,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationSnapshot {
    pub url: String,
    pub title: String,
    pub loading: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load_error: Option<PreviewAutomationLoadError>,
    pub visible_text: String,
    pub accessibility_tree: Value,
    pub console_entries: Vec<PreviewAutomationConsoleEntry>,
    pub network_entries: Vec<PreviewAutomationNetworkEntry>,
    pub action_timeline: Vec<PreviewAutomationActionEvent>,
    pub screenshot: PreviewAutomationSnapshotScreenshot,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_screenshot: Option<PreviewAutomationSnapshotFullScreenshot>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationSnapshotScreenshot {
    pub mime_type: lit::ImagePng,
    pub data: String,
    #[serde(deserialize_with = "de_i64")]
    pub width: i64,
    #[serde(deserialize_with = "de_i64")]
    pub height: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationSnapshotFullScreenshot {
    pub data: String,
    #[serde(deserialize_with = "de_i64")]
    pub width: i64,
    #[serde(deserialize_with = "de_i64")]
    pub height: i64,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationSnapshotInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_screenshot: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pixels_required: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationSnapshotMetadata {
    pub url: String,
    pub title: String,
    pub loading: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load_error: Option<PreviewAutomationLoadError>,
    pub visible_text: String,
    pub accessibility_tree: Value,
    pub console_entries: Vec<PreviewAutomationConsoleEntry>,
    pub network_entries: Vec<PreviewAutomationNetworkEntry>,
    pub action_timeline: Vec<PreviewAutomationActionEvent>,
    pub screenshot: PreviewAutomationSnapshotMetadataScreenshot,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_screenshot: Option<PreviewAutomationSnapshotFullScreenshot>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationSnapshotMetadataScreenshot {
    #[serde(deserialize_with = "de_i64")]
    pub width: i64,
    #[serde(deserialize_with = "de_i64")]
    pub height: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationStatus {
    pub available: bool,
    pub visible: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_visible_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_warning: Option<String>,
    #[serde(deserialize_with = "de_option_string_2_2")]
    pub tab_id: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub url: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub title: Option<String>,
    pub loading: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load_error: Option<PreviewAutomationLoadError>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control: Option<PreviewAutomationStatusControl>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub dialog: Option<Option<PreviewAutomationStatusDialog>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewport_setting: Option<PreviewViewportSetting>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewport: Option<PreviewRenderedViewportSize>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub file_chooser: Option<Option<PreviewAutomationStatusFileChooser>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub downloads: Option<Vec<PreviewAutomationStatusDownloadsItem>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tabs: Option<Vec<PreviewAutomationStatusTabsItem>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profiles: Option<Vec<PreviewAutomationProfile>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub default_profile_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationStatusControl {
    pub owner: PreviewAutomationTabOwner,
    pub owned_by_caller: bool,
    #[serde(serialize_with = "json::numbers")]
    pub generation: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationStatusDialog {
    pub r#type: String,
    pub message: String,
    pub default_value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_challenge_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationStatusFileChooser {
    pub multiple: bool,
    pub accept: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationStatusDownloadsItem {
    pub file_name: String,
    pub path: String,
    #[serde(serialize_with = "json::numbers")]
    pub size_bytes: f64,
    pub url: String,
    pub completed_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationStatusTabsItem {
    #[serde(deserialize_with = "de_string_5")]
    pub tab_id: String,
    #[serde(deserialize_with = "de::required")]
    pub url: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub opener_tab_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<PreviewAutomationTabOwner>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owned_by_caller: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub profile_id: Option<String>,
}

tagged_union! {
pub enum PreviewAutomationStreamEvent: "type" {
Connected(PreviewAutomationStreamEventConnected) = Some("connected"),
Request(PreviewAutomationStreamEventRequest) = Some("request"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationStreamEventConnected {
    pub r#type: lit::Connected,
    #[serde(deserialize_with = "de_string_3")]
    pub connection_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationStreamEventRequest {
    pub r#type: lit::Request,
    #[serde(deserialize_with = "de_string_3")]
    pub connection_id: String,
    pub request: PreviewAutomationRequest,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationTabTargetInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub tab_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationTimeoutDetail {
    #[serde(deserialize_with = "de_u64_2")]
    pub timeout_ms: u64,
    #[serde(deserialize_with = "de_vec_preview_automation_snapshot_stage")]
    pub pending_stages: Vec<PreviewAutomationSnapshotStage>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self")]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationTypeInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub tab_id: Option<String>,
    pub text: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub selector: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub locator: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clear: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub timeout_ms: Option<u64>,
}
checked!(
    PreviewAutomationTypeInput,
    check_preview_automation_type_input
);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self")]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationUploadInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub tab_id: Option<String>,
    #[serde(deserialize_with = "de_vec_string_2")]
    pub paths: Vec<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub selector: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub locator: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub timeout_ms: Option<u64>,
}
checked!(
    PreviewAutomationUploadInput,
    check_preview_automation_upload_input
);

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(remote = "Self")]
#[serde(rename_all = "camelCase")]
pub struct PreviewAutomationWaitForInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub tab_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub selector: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub locator: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_6"
    )]
    pub text: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub url_includes: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub timeout_ms: Option<u64>,
}
checked!(
    PreviewAutomationWaitForInput,
    check_preview_automation_wait_for_input
);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewUrlResolution {
    pub requested_url: String,
    pub resolved_url: String,
    pub resolution_kind: PreviewUrlResolutionResolutionKind,
    pub environment_id: EnvironmentId,
}

string_enum! {
pub enum PreviewUrlResolutionResolutionKind {
Direct = "direct",
DirectPrivateNetwork = "direct-private-network",
}
}

pub type PreviewAutomationClientId = String;

pub type PreviewAutomationConnectionId = String;

fn check_string(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trimmed, Rule::Min(1), Rule::Max(2048)])?;
    Ok(())
}

fn de_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_u64(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Gt(0.0), Rule::Lt(65536.0)])?;
    Ok(())
}

fn de_u64<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64(&mut value).map_err(D::Error::custom)?;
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
        check::text(x0, &[Rule::Trim, Rule::NonBlank, Rule::Max(128)])?;
    }
    Ok(())
}

fn de_option_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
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
    let mut value = <Option<i64>>::deserialize(d)?;
    check_option_i64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_u64(v: &mut Option<u64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::SafeInt, Rule::Gt(0.0), Rule::Le(60000.0)])?;
    }
    Ok(())
}

fn de_option_u64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = <Option<u64>>::deserialize(d)?;
    check_option_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_u64_2(v: &mut Option<u64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::SafeInt, Rule::Ge(1.0), Rule::Le(3.0)])?;
    }
    Ok(())
}

fn de_option_u64_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = <Option<u64>>::deserialize(d)?;
    check_option_u64_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_preview_automation_click_input(v: &PreviewAutomationClickInput) -> check::Checked {
    custom::pointer_target(
        v.selector.is_some(),
        v.locator.is_some(),
        v.x.is_some(),
        v.y.is_some(),
    )?;
    Ok(())
}

fn check_string_3(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(64)])?;
    Ok(())
}

fn de_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_u64_2(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Gt(0.0)])?;
    Ok(())
}

fn de_u64_2<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_u64_3(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(0.0)])?;
    Ok(())
}

fn de_u64_3<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_3(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank, Rule::Max(64)])?;
    }
    Ok(())
}

fn de_option_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_u64_3(v: &mut Option<u64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::SafeInt, Rule::Gt(0.0)])?;
    }
    Ok(())
}

fn de_option_u64_3<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = <Option<u64>>::deserialize(d)?;
    check_option_u64_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_u64_4(v: &mut Option<u64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::SafeInt, Rule::Ge(0.0)])?;
    }
    Ok(())
}

fn de_option_u64_4<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = <Option<u64>>::deserialize(d)?;
    check_option_u64_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_vec_preview_automation_snapshot_s(
    v: &mut Option<Vec<PreviewAutomationSnapshotStage>>,
) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::max_items(x0.len(), 5)?;
    }
    Ok(())
}

fn de_option_vec_preview_automation_snapshot_s<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<PreviewAutomationSnapshotStage>>, D::Error> {
    let mut value = <Option<Vec<PreviewAutomationSnapshotStage>>>::deserialize(d)?;
    check_option_vec_preview_automation_snapshot_s(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_4(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(64000)])?;
    Ok(())
}

fn de_string_4<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_5(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(128)])?;
    Ok(())
}

fn de_string_5<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_5(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_preview_automation_hover_input(v: &PreviewAutomationHoverInput) -> check::Checked {
    custom::pointer_target(
        v.selector.is_some(),
        v.locator.is_some(),
        v.x.is_some(),
        v.y.is_some(),
    )?;
    Ok(())
}

fn check_i64(v: &mut i64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt])?;
    Ok(())
}

fn de_i64<'de, D: Deserializer<'de>>(d: D) -> Result<i64, D::Error> {
    let mut value = <i64>::deserialize(d)?;
    check_i64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_4(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trimmed, Rule::Min(1), Rule::Max(2048)])?;
    }
    Ok(())
}

fn de_option_string_4<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_preview_automation_navigate_input(v: &PreviewAutomationNavigateInput) -> check::Checked {
    custom::url_or_target(v.url.is_some(), v.target.is_some())?;
    Ok(())
}

fn check_preview_automation_open_input(v: &PreviewAutomationOpenInput) -> check::Checked {
    custom::open_tab(v.tab_id.is_some(), v.reuse_existing_tab)?;
    Ok(())
}

fn check_string_6(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trimmed, Rule::Min(1)])?;
    Ok(())
}

fn de_string_6<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_6(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_7(v: &mut String) -> check::Checked {
    check::text(
        v,
        &[
            Rule::Trim,
            Rule::NonBlank,
            Rule::Max(64),
            Rule::Pattern("^[^\\p{Cc}]+$"),
        ],
    )?;
    Ok(())
}

fn de_string_7<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_7(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_u64_5(v: &mut Option<u64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::SafeInt, Rule::Ge(240.0), Rule::Le(3840.0)])?;
    }
    Ok(())
}

fn de_option_u64_5<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = <Option<u64>>::deserialize(d)?;
    check_option_u64_5(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_preview_automation_resize_input(v: &PreviewAutomationResizeInput) -> check::Checked {
    custom::resize(v)?;
    Ok(())
}

fn check_preview_automation_scroll_input(v: &PreviewAutomationScrollInput) -> check::Checked {
    custom::scroll(
        v.selector.is_some(),
        v.locator.is_some(),
        v.delta_x.is_some() || v.delta_y.is_some(),
    )?;
    Ok(())
}

fn check_vec_string(v: &mut [String]) -> check::Checked {
    check::max_items(v.len(), 100)?;
    Ok(())
}

fn de_vec_string<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    let mut value = <Vec<String>>::deserialize(d)?;
    check_vec_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_preview_automation_select_input(v: &PreviewAutomationSelectInput) -> check::Checked {
    custom::one_selector(v.selector.is_some(), v.locator.is_some())?;
    Ok(())
}

fn de_option_string_2_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::required(d)?;
    check_option_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_5(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(
            x0,
            &[
                Rule::Trim,
                Rule::NonBlank,
                Rule::Max(64),
                Rule::Pattern("^[^\\p{Cc}]+$"),
            ],
        )?;
    }
    Ok(())
}

fn de_option_string_5<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_5(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_vec_preview_automation_snapshot_stage(
    v: &mut [PreviewAutomationSnapshotStage],
) -> check::Checked {
    check::max_items(v.len(), 5)?;
    Ok(())
}

fn de_vec_preview_automation_snapshot_stage<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<PreviewAutomationSnapshotStage>, D::Error> {
    let mut value = <Vec<PreviewAutomationSnapshotStage>>::deserialize(d)?;
    check_vec_preview_automation_snapshot_stage(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_preview_automation_type_input(v: &PreviewAutomationTypeInput) -> check::Checked {
    custom::at_most_one_selector(v.selector.is_some(), v.locator.is_some())?;
    Ok(())
}

fn check_vec_string_2(v: &mut [String]) -> check::Checked {
    check::max_items(v.len(), 20)?;
    for x0 in v.iter_mut() {
        check::text(x0, &[Rule::Min(1)])?;
    }
    Ok(())
}

fn de_vec_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    let mut value = <Vec<String>>::deserialize(d)?;
    check_vec_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_preview_automation_upload_input(v: &PreviewAutomationUploadInput) -> check::Checked {
    custom::at_most_one_selector(v.selector.is_some(), v.locator.is_some())?;
    Ok(())
}

fn check_option_string_6(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::NonBlank])?;
    }
    Ok(())
}

fn de_option_string_6<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_6(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_preview_automation_wait_for_input(v: &PreviewAutomationWaitForInput) -> check::Checked {
    custom::wait_condition(
        v.selector.is_some(),
        v.locator.is_some(),
        v.text.is_some(),
        v.url_includes.is_some(),
    )?;
    Ok(())
}
