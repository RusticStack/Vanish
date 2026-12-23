//! Types of `packages/contracts/src/providerPolicy.ts`.

use crate::check::{self, Rule};
use crate::de;
use crate::lit;
#[allow(unused_imports)]
use crate::*;
use indexmap::IndexMap;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

string_enum! {
pub enum ProviderApprovalDecision {
Accept = "accept",
AcceptForSession = "acceptForSession",
AcceptAlways = "acceptAlways",
Decline = "decline",
Cancel = "cancel",
}
}

string_enum! {
pub enum ProviderApprovalFullAccessOverride {
AskRule = "ask_rule",
ProviderCheck = "provider_check",
}
}

string_enum! {
pub enum ProviderApprovalPolicy {
Untrusted = "untrusted",
OnFailure = "on-failure",
OnRequest = "on-request",
Never = "never",
}
}

string_enum! {
pub enum ProviderInteractionMode {
Default = "default",
Plan = "plan",
}
}

string_enum! {
pub enum ProviderRequestKind {
Command = "command",
FileRead = "file-read",
FileChange = "file-change",
McpElicitation = "mcp-elicitation",
Permission = "permission",
}
}

string_enum! {
pub enum ProviderSandboxMode {
ReadOnly = "read-only",
WorkspaceWrite = "workspace-write",
DangerFullAccess = "danger-full-access",
}
}

string_enum! {
pub enum RuntimeMode {
ApprovalRequired = "approval-required",
AutoAcceptEdits = "auto-accept-edits",
Auto = "auto",
FullAccess = "full-access",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderApprovalOption {
    pub decision: ProviderApprovalDecision,
    #[serde(deserialize_with = "de_string")]
    pub label: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub warning: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub scope: Option<lit::Project>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderApprovalPushHooks {
    pub branch: String,
    pub files: Vec<String>,
    pub commands: Vec<ProviderApprovalPushHooksCommandsItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderApprovalPushHooksCommandsItem {
    pub name: String,
    pub command: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserInputAttachmentAnswerPayload {
    #[serde(deserialize_with = "de_string")]
    pub request_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question_text_by_id: Option<IndexMap<String, String>>,
    pub answers: IndexMap<String, Value>,
    #[serde(deserialize_with = "de_index_map_string_vec_user_input_attachme")]
    pub attachments_by_question_id:
        IndexMap<String, Vec<UserInputAttachmentAnswerPayloadAttachmentsByQuestionIdValueItem>>,
}

tagged_union! {
pub enum UserInputAttachmentAnswerPayloadAttachmentsByQuestionIdValueItem: "type" {
Image(Box<ChatImageAttachment>) = Some("image"),
File(ChatFileAttachment) = Some("file"),
}
}

pub type ProviderUserInputAnswers = IndexMap<String, Value>;

pub type UserInputAttachments =
    IndexMap<String, Vec<UserInputAttachmentAnswerPayloadAttachmentsByQuestionIdValueItem>>;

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

fn check_index_map_string_vec_user_input_attachme(
    v: &mut IndexMap<String, Vec<UserInputAttachmentAnswerPayloadAttachmentsByQuestionIdValueItem>>,
) -> check::Checked {
    for x0 in v.values_mut() {
        check::max_items(x0.len(), 100)?;
    }
    Ok(())
}

fn de_index_map_string_vec_user_input_attachme<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<
    IndexMap<String, Vec<UserInputAttachmentAnswerPayloadAttachmentsByQuestionIdValueItem>>,
    D::Error,
> {
    let mut value = <IndexMap<
        String,
        Vec<UserInputAttachmentAnswerPayloadAttachmentsByQuestionIdValueItem>,
    >>::deserialize(d)?;
    check_index_map_string_vec_user_input_attachme(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}
