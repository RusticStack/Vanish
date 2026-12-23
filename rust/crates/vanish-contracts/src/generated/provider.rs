//! Types of `packages/contracts/src/provider.ts`.

use crate::check::{self, Rule};
use crate::custom;
use crate::de;
use crate::lit;
#[allow(unused_imports)]
use crate::*;
use indexmap::IndexMap;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

string_enum! {
pub enum McpGatewayUnavailableReason {
TurnedOff = "turned-off",
LabsOff = "labs-off",
RunsLocally = "runs-locally",
InsecureAddress = "insecure-address",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpGatewayServer {
    #[serde(deserialize_with = "de_string")]
    pub name: String,
    pub summary: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub unavailable: Option<McpGatewayUnavailableReason>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub icon: Option<String>,
    pub sign_in: McpGatewayServerSignIn,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub unreachable_reason: Option<lit::UntrustedCertificate>,
}

string_enum! {
pub enum McpGatewayServerSignIn {
SignedIn = "signed-in",
SignedOut = "signed-out",
NoSignIn = "no-sign-in",
Unreachable = "unreachable",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpGatewayServerInput {
    #[serde(deserialize_with = "de_string")]
    pub server: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub project_id: Option<ProjectId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpGatewayServers {
    pub enabled: bool,
    pub servers: Vec<McpGatewayServer>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub project_id: Option<ProjectId>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpGatewayServersInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub project_id: Option<ProjectId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpGatewaySignInCompleteInput {
    #[serde(deserialize_with = "de_string")]
    pub server: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub project_id: Option<ProjectId>,
    #[serde(deserialize_with = "de_string_2")]
    pub callback_url: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpGatewaySignInStartResult {
    #[serde(deserialize_with = "de_string_3")]
    pub authorization_url: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpGatewaySignOutInput {
    #[serde(deserialize_with = "de_string")]
    pub server: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub project_id: Option<ProjectId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub removing_from: Option<Option<ProjectId>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerIcons {
    #[serde(deserialize_with = "de_index_map_string_string")]
    pub icons: IndexMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderMcpSignInCompleteInput {
    pub thread_id: ThreadId,
    pub provider_thread_id: ProviderThreadId,
    #[serde(deserialize_with = "de_string")]
    pub server: String,
    #[serde(deserialize_with = "de_string_2")]
    pub callback_url: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderMcpSignInCompleteResult {
    pub signed_in_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderMcpSignInError {
    #[serde(rename = "_tag")]
    pub tag: lit::ProviderMcpSignInError,
    pub server: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderMcpSignInStartInput {
    pub thread_id: ThreadId,
    pub provider_thread_id: ProviderThreadId,
    #[serde(deserialize_with = "de_string")]
    pub server: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderMcpSignInStartResult {
    #[serde(deserialize_with = "de_option_string")]
    pub authorization_url: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub signed_in_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderSendTurnInput {
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub input: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_chat_attachment"
    )]
    pub attachments: Option<Vec<ChatAttachment>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_selection: Option<ModelSelection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interaction_mode: Option<ProviderInteractionMode>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderUploadFeedbackError {
    #[serde(rename = "_tag")]
    pub tag: lit::ProviderUploadFeedbackError,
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
pub struct ProviderUploadFeedbackInput {
    pub thread_id: ThreadId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_3"
    )]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderUploadFeedbackResult {
    #[serde(deserialize_with = "de_string_4")]
    pub feedback_id: String,
}

pub type McpServerName = String;

fn check_string(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(256)])?;
    Ok(())
}

fn de_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_2(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(16384)])?;
    Ok(())
}

fn de_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_3(v: &mut String) -> check::Checked {
    check::text(
        v,
        &[
            Rule::Trim,
            Rule::NonBlank,
            Rule::Max(16384),
            Rule::Pattern("(?i)^https?://"),
        ],
    )?;
    Ok(())
}

fn de_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_index_map_string_string(v: &mut IndexMap<String, String>) -> check::Checked {
    check::map_keys(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(256)])?;
    Ok(())
}

fn de_index_map_string_string<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<IndexMap<String, String>, D::Error> {
    let mut value = <IndexMap<String, String>>::deserialize(d)?;
    check_index_map_string_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(
            x0,
            &[
                Rule::Trim,
                Rule::NonBlank,
                Rule::Max(16384),
                Rule::Pattern("(?i)^https?://"),
            ],
        )?;
    }
    Ok(())
}

fn de_option_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::required(d)?;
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

fn check_option_vec_chat_attachment(v: &mut Option<Vec<ChatAttachment>>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        custom::attachment_limits(x0)?;
    }
    Ok(())
}

fn de_option_vec_chat_attachment<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<ChatAttachment>>, D::Error> {
    let mut value = <Option<Vec<ChatAttachment>>>::deserialize(d)?;
    check_option_vec_chat_attachment(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_3(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank])?;
    }
    Ok(())
}

fn de_option_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_4(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank])?;
    Ok(())
}

fn de_string_4<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}
