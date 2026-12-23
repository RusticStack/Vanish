//! Types of `packages/contracts/src/environmentHttp.ts`.

use crate::check::{self, Rule};
use crate::custom;
use crate::de;
use crate::lit;
#[allow(unused_imports)]
use crate::*;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

string_enum! {
pub enum EnvironmentAuthCredentialFailureReason {
SessionExpired = "session_expired",
SessionRevoked = "session_revoked",
}
}

string_enum! {
pub enum EnvironmentAuthInvalidReason {
MissingCredential = "missing_credential",
InvalidCredential = "invalid_credential",
}
}

string_enum! {
pub enum EnvironmentInternalErrorReason {
BootstrapValidationFailed = "bootstrap_validation_failed",
BrowserSessionIssuanceFailed = "browser_session_issuance_failed",
BrowserSessionCookieFailed = "browser_session_cookie_failed",
AccessTokenIssuanceFailed = "access_token_issuance_failed",
WebsocketTicketIssuanceFailed = "websocket_ticket_issuance_failed",
PairingCredentialIssuanceFailed = "pairing_credential_issuance_failed",
PairingLinksLoadFailed = "pairing_links_load_failed",
PairingLinkRevokeFailed = "pairing_link_revoke_failed",
ClientSessionsLoadFailed = "client_sessions_load_failed",
ClientSessionRevokeFailed = "client_session_revoke_failed",
ProjectSnapshotFailed = "project_snapshot_failed",
ProjectMutationFailed = "project_mutation_failed",
OrchestrationSnapshotFailed = "orchestration_snapshot_failed",
OrchestrationThreadSnapshotFailed = "orchestration_thread_snapshot_failed",
OrchestrationThreadBoundedSnapshotFailed = "orchestration_thread_bounded_snapshot_failed",
OrchestrationThreadHistoryFailed = "orchestration_thread_history_failed",
PreviewOpenFailed = "preview_open_failed",
InternalError = "internal_error",
}
}

string_enum! {
pub enum EnvironmentRequestInvalidReason {
InvalidScope = "invalid_scope",
ScopeNotGranted = "scope_not_granted",
InvalidCommand = "invalid_command",
ProjectNotEmpty = "project_not_empty",
InvalidHistoryCursor = "invalid_history_cursor",
ThreadTranscriptTooLarge = "thread_transcript_too_large",
SessionKeyRequired = "session_key_required",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentAuthInvalidError {
    #[serde(rename = "_tag")]
    pub tag: lit::EnvironmentAuthInvalidError,
    pub code: lit::AuthInvalid,
    pub reason: EnvironmentAuthInvalidReason,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_lenient_option_environment_auth_credential_failu"
    )]
    pub credential_failure_reason: Option<EnvironmentAuthCredentialFailureReason>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub dpop_failure_reason: Option<DpopFailureReason>,
    #[serde(deserialize_with = "de_string")]
    pub trace_id: String,
}

tagged_union! {
pub enum EnvironmentHttpCommonError: "_tag" {
EnvironmentRequestInvalidError(EnvironmentRequestInvalidError) = Some("EnvironmentRequestInvalidError"),
EnvironmentAuthInvalidError(EnvironmentAuthInvalidError) = Some("EnvironmentAuthInvalidError"),
EnvironmentOperationForbiddenError(EnvironmentOperationForbiddenError) = Some("EnvironmentOperationForbiddenError"),
EnvironmentResourceNotFoundError(EnvironmentResourceNotFoundError) = Some("EnvironmentResourceNotFoundError"),
EnvironmentInternalError(EnvironmentInternalError) = Some("EnvironmentInternalError"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentRequestInvalidError {
    #[serde(rename = "_tag")]
    pub tag: lit::EnvironmentRequestInvalidError,
    pub code: lit::InvalidRequest,
    pub reason: EnvironmentRequestInvalidReason,
    #[serde(deserialize_with = "de_string")]
    pub trace_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentOperationForbiddenError {
    #[serde(rename = "_tag")]
    pub tag: lit::EnvironmentOperationForbiddenError,
    pub code: lit::OperationForbidden,
    pub reason: lit::CurrentSessionRevokeNotAllowed,
    #[serde(deserialize_with = "de_string")]
    pub trace_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentResourceNotFoundError {
    #[serde(rename = "_tag")]
    pub tag: lit::EnvironmentResourceNotFoundError,
    pub code: lit::NotFound,
    pub reason: lit::ThreadNotFound,
    #[serde(deserialize_with = "de_string")]
    pub trace_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentInternalError {
    #[serde(rename = "_tag")]
    pub tag: lit::EnvironmentInternalError,
    pub code: lit::InternalError,
    pub reason: EnvironmentInternalErrorReason,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub detail: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub trace_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentHttpForbiddenError {
    #[serde(rename = "_tag")]
    pub tag: lit::EnvironmentHttpForbiddenError,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentHttpInternalServerError {
    #[serde(rename = "_tag")]
    pub tag: lit::EnvironmentHttpInternalServerError,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentHttpUnauthorizedError {
    #[serde(rename = "_tag")]
    pub tag: lit::EnvironmentHttpUnauthorizedError,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentOrchestrationShellSnapshotQuery {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub omit_idle_subagents: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub omit_older_settled: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub resume_from: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub compact_shell: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub compact_ids: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentOrchestrationThreadBoundedSnapshotQuery {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub defer_work: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub defer_turns: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub compact_turn_items: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub dedupe_bodies: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub compact_ids: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub compact_item_bodies: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub prune_off_window_messages: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub history_gap: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentOrchestrationThreadHistoryQuery {
    #[serde(deserialize_with = "de_string")]
    pub cursor: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub through_entry_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub through_start: Option<lit::N12>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<EnvironmentOrchestrationThreadHistoryQueryView>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub defer_work: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub defer_turns: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub detach: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub dedupe_bodies: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub compact_ids: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub compact_item_bodies: Option<String>,
}

string_enum! {
pub enum EnvironmentOrchestrationThreadHistoryQueryView {
Conversation = "conversation",
Activity = "activity",
Work = "work",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentPreviewOpenRequest {
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de_string_2")]
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentPreviewOpenResult {
    pub target: BrowserLinkTarget,
}

pub type EnvironmentPreviewOpenUrl = String;

fn de_lenient_option_environment_auth_credential_failu<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<EnvironmentAuthCredentialFailureReason>, D::Error> {
    de::lenient(d, |_| Ok(()))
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

fn check_string_2(v: &mut String) -> check::Checked {
    check::text(
        v,
        &[
            Rule::Trim,
            Rule::NonBlank,
            Rule::Max(2048),
            Rule::Custom(custom::http_url),
        ],
    )?;
    Ok(())
}

fn de_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}
