//! Types of `packages/contracts/src/providerSetup.ts`.

use crate::check::{self, Rule};
use crate::de;
use crate::json;
use crate::lit;
#[allow(unused_imports)]
use crate::*;
use indexmap::IndexMap;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatGptHandoffInput {
    pub instance_id: ProviderInstanceId,
    pub environment_id: EnvironmentId,
    #[serde(deserialize_with = "de_string")]
    pub attempt_id: String,
    #[serde(deserialize_with = "de_string_2")]
    pub return_url: String,
    #[serde(deserialize_with = "de::required")]
    pub profile: Option<ChatGptReconnectProfile>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatGptReconnectProfile {
    #[serde(deserialize_with = "de_string_3")]
    pub client_id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub subject: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub email: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub redirect_uri: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub connection_label: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub sharing_enabled: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub id_token_hint: Option<String>,
}

tagged_union! {
pub enum ChatGptHandoffState: "phase" {
Auth(Box<ChatGptHandoffStateAuth>) = Some("auth"),
Finished(Box<ChatGptHandoffStateFinished>) = Some("finished"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatGptHandoffStateAuth {
    pub phase: lit::Auth,
    pub state: ProviderAuthState,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAuthState {
    pub instance_id: ProviderInstanceId,
    pub phase: ProviderAuthStatePhase,
    #[serde(deserialize_with = "de_option_string_3")]
    pub flow_id: Option<String>,
    #[serde(deserialize_with = "de_option_string_4")]
    pub authorization_url: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub expires_at: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub message: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_provider_auth_method"
    )]
    pub methods: Option<Vec<ProviderAuthMethod>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_lenient_option_option_provider_auth_interaction"
    )]
    pub interaction: Option<Option<ProviderAuthInteraction>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_lenient_option_provider_auth_state_credential_ow"
    )]
    pub credential_owner: Option<ProviderAuthStateCredentialOwner>,
}

string_enum! {
pub enum ProviderAuthStatePhase {
Idle = "idle",
Starting = "starting",
Waiting = "waiting",
Verifying = "verifying",
Succeeded = "succeeded",
Failed = "failed",
Cancelled = "cancelled",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAuthMethod {
    #[serde(deserialize_with = "de_string_4")]
    pub id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub account_email: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub can_remove: Option<bool>,
    #[serde(deserialize_with = "de_string_5")]
    pub name: String,
    #[serde(deserialize_with = "de::required")]
    pub description: Option<String>,
    pub r#type: ProviderAuthMethodType,
}

string_enum! {
pub enum ProviderAuthMethodType {
Agent = "agent",
Terminal = "terminal",
Credentials = "credentials",
}
}

tagged_union! {
pub enum ProviderAuthInteraction: "type" {
Browser(ProviderAuthInteractionBrowser) = Some("browser"),
DeviceCode(ProviderAuthInteractionDeviceCode) = Some("deviceCode"),
Terminal(ProviderAuthInteractionTerminal) = Some("terminal"),
Credentials(ProviderAuthInteractionCredentials) = Some("credentials"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAuthInteractionBrowser {
    pub r#type: lit::Browser,
    #[serde(deserialize_with = "de_string_4")]
    pub id: String,
    #[serde(deserialize_with = "de_string_6")]
    pub url: String,
    pub requires_consent: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub accepts_callback: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub callback_kind: Option<ProviderAuthInteractionBrowserCallbackKind>,
}

string_enum! {
pub enum ProviderAuthInteractionBrowserCallbackKind {
Url = "url",
Code = "code",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAuthInteractionDeviceCode {
    pub r#type: lit::DeviceCode,
    #[serde(deserialize_with = "de_string_4")]
    pub id: String,
    #[serde(deserialize_with = "de_string_6")]
    pub url: String,
    #[serde(deserialize_with = "de_string_7")]
    pub user_code: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAuthInteractionTerminal {
    pub r#type: lit::Terminal,
    #[serde(deserialize_with = "de_string_4")]
    pub id: String,
    #[serde(deserialize_with = "de_string_8")]
    pub output: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub output_offset: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAuthInteractionCredentials {
    pub r#type: lit::Credentials,
    #[serde(deserialize_with = "de_string_4")]
    pub id: String,
    #[serde(deserialize_with = "de_vec_provider_auth_interaction_credential")]
    pub fields: Vec<ProviderAuthInteractionCredentialsFieldsItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAuthInteractionCredentialsFieldsItem {
    #[serde(deserialize_with = "de_string_4")]
    pub name: String,
    #[serde(deserialize_with = "de_string_5")]
    pub label: String,
    pub secret: bool,
}

string_enum! {
pub enum ProviderAuthStateCredentialOwner {
Provider = "provider",
T3 = "t3",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatGptHandoffStateFinished {
    pub phase: lit::Finished,
    pub profile: ChatGptTransferredProfile,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatGptTransferredProfile {
    pub registration: ChatGptReconnectProfile,
    pub credentials: ChatGptTransferredProfileCredentials,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatGptTransferredProfileCredentials {
    pub client_id: String,
    #[serde(deserialize_with = "de_string_9")]
    pub access_token: String,
    #[serde(deserialize_with = "de_option_string_2_2")]
    pub refresh_token: Option<String>,
    #[serde(deserialize_with = "de_string_9")]
    pub id_token: String,
    pub issuer: String,
    #[serde(serialize_with = "json::numbers")]
    pub expires_at: f64,
    #[serde(deserialize_with = "de::required", serialize_with = "json::numbers")]
    pub earliest_refresh_at: Option<f64>,
    pub scopes: Vec<String>,
    pub subject: String,
    #[serde(deserialize_with = "de::required")]
    pub email: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatGptImportProfileInput {
    pub instance_id: ProviderInstanceId,
    pub profile: ChatGptTransferredProfile,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatGptReconnectProfileInput {
    pub instance_id: ProviderInstanceId,
    pub method_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAuthCancelInput {
    pub instance_id: ProviderInstanceId,
    #[serde(deserialize_with = "de_string_4")]
    pub flow_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAuthCompleteInput {
    pub instance_id: ProviderInstanceId,
    #[serde(deserialize_with = "de_string_4")]
    pub flow_id: String,
    #[serde(deserialize_with = "de_string_10")]
    pub callback_url: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAuthRemoveMethodInput {
    pub instance_id: ProviderInstanceId,
    #[serde(deserialize_with = "de_string_4")]
    pub method_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAuthRespondInput {
    pub instance_id: ProviderInstanceId,
    #[serde(deserialize_with = "de_string_4")]
    pub flow_id: String,
    #[serde(deserialize_with = "de_string_4")]
    pub interaction_id: String,
    pub response: ProviderAuthResponse,
}

tagged_union! {
pub enum ProviderAuthResponse: "type" {
Browser(ProviderAuthResponseBrowser) = Some("browser"),
Terminal(ProviderAuthResponseTerminal) = Some("terminal"),
Credentials(ProviderAuthResponseCredentials) = Some("credentials"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAuthResponseBrowser {
    pub r#type: lit::Browser,
    pub action: ProviderAuthResponseBrowserAction,
}

string_enum! {
pub enum ProviderAuthResponseBrowserAction {
Accept = "accept",
Decline = "decline",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAuthResponseTerminal {
    pub r#type: lit::Terminal,
    #[serde(deserialize_with = "de_string_2")]
    pub data: String,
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
    pub size: Option<ProviderAuthResponseTerminalSize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAuthResponseTerminalSize {
    #[serde(deserialize_with = "de_u64")]
    pub cols: u64,
    #[serde(deserialize_with = "de_u64_2")]
    pub rows: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAuthResponseCredentials {
    pub r#type: lit::Credentials,
    #[serde(deserialize_with = "de_index_map_string_string")]
    pub values: IndexMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAuthStartInput {
    pub instance_id: ProviderInstanceId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_3_2"
    )]
    pub method_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub return_url: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub callback_mode: Option<ProviderAuthStartInputCallbackMode>,
}

string_enum! {
pub enum ProviderAuthStartInputCallbackMode {
Server = "server",
Client = "client",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderInstallCancelInput {
    pub instance_id: ProviderInstanceId,
    #[serde(deserialize_with = "de_string_4")]
    pub operation_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderInstallState {
    pub driver: ProviderDriverKind,
    #[serde(deserialize_with = "de_option_string_3")]
    pub operation_id: Option<String>,
    pub phase: ProviderInstallStatePhase,
    #[serde(deserialize_with = "de_u64_3")]
    pub downloaded_bytes: u64,
    #[serde(deserialize_with = "de_option_u64_2")]
    pub total_bytes: Option<u64>,
    #[serde(deserialize_with = "de_option_string_5_2")]
    pub version: Option<String>,
    #[serde(deserialize_with = "de_option_string_5_2")]
    pub installed_version: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_string"
    )]
    pub executable_path: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub source: Option<Option<ProviderInstallStateSource>>,
    pub can_remove: bool,
    #[serde(deserialize_with = "de::required")]
    pub message: Option<String>,
}

string_enum! {
pub enum ProviderInstallStatePhase {
Idle = "idle",
Downloading = "downloading",
Extracting = "extracting",
Verifying = "verifying",
Succeeded = "succeeded",
Failed = "failed",
Cancelled = "cancelled",
}
}

string_enum! {
pub enum ProviderInstallStateSource {
Managed = "managed",
Local = "local",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderSetupError {
    #[serde(rename = "_tag")]
    pub tag: lit::ProviderSetupError,
    pub instance_id: ProviderInstanceId,
    pub operation: String,
    pub detail: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub cause: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderSetupInput {
    pub instance_id: ProviderInstanceId,
}

pub type SignInUrl = String;

fn check_string(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Max(128)])?;
    Ok(())
}

fn de_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_2(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Max(4096)])?;
    Ok(())
}

fn de_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_3(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Pattern("^oaiapp_[0-9A-Za-z_-]+$")])?;
    Ok(())
}

fn de_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(
            x0,
            &[Rule::Pattern(
                "^http://(?:127\\.0\\.0\\.1|localhost):[1-9][0-9]{0,4}/auth/callback$",
            )],
        )?;
    }
    Ok(())
}

fn de_option_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::some(d)?;
    check_option_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_2(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Max(16384)])?;
    }
    Ok(())
}

fn de_option_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::some(d)?;
    check_option_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_3(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank, Rule::Max(128)])?;
    }
    Ok(())
}

fn de_option_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::required(d)?;
    check_option_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_4(v: &mut Option<String>) -> check::Checked {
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

fn de_option_string_4<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::required(d)?;
    check_option_string_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_vec_provider_auth_method(
    v: &mut Option<Vec<ProviderAuthMethod>>,
) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::max_items(x0.len(), 32)?;
    }
    Ok(())
}

fn de_option_vec_provider_auth_method<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<ProviderAuthMethod>>, D::Error> {
    let mut value = de::some::<D, de::Readable<ProviderAuthMethod>>(d)?.map(|v| v.0);
    check_option_vec_provider_auth_method(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_lenient_option_option_provider_auth_interaction<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Option<ProviderAuthInteraction>>, D::Error> {
    de::lenient(d, |_| Ok(()))
}

fn de_lenient_option_provider_auth_state_credential_ow<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<ProviderAuthStateCredentialOwner>, D::Error> {
    de::lenient(d, |_| Ok(()))
}

fn check_string_4(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(128)])?;
    Ok(())
}

fn de_string_4<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_5(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank])?;
    }
    Ok(())
}

fn de_option_string_5<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_5(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_5(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank])?;
    Ok(())
}

fn de_string_5<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_5(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_6(v: &mut String) -> check::Checked {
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

fn de_string_6<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_6(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_7(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(256)])?;
    Ok(())
}

fn de_string_7<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_7(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_8(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Max(16384)])?;
    Ok(())
}

fn de_string_8<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_8(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_u64(v: &mut Option<u64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::SafeInt, Rule::Ge(0.0)])?;
    }
    Ok(())
}

fn de_option_u64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = de::some(d)?;
    check_option_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_vec_provider_auth_interaction_credential(
    v: &mut [ProviderAuthInteractionCredentialsFieldsItem],
) -> check::Checked {
    check::max_items(v.len(), 16)?;
    Ok(())
}

fn de_vec_provider_auth_interaction_credential<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<ProviderAuthInteractionCredentialsFieldsItem>, D::Error> {
    let mut value = <Vec<ProviderAuthInteractionCredentialsFieldsItem>>::deserialize(d)?;
    check_vec_provider_auth_interaction_credential(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_9(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Min(1), Rule::Max(16384)])?;
    Ok(())
}

fn de_string_9<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_9(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_option_string_2_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::required(d)?;
    check_option_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_10(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(16384)])?;
    Ok(())
}

fn de_string_10<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_10(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_u64(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(1.0), Rule::Le(500.0)])?;
    Ok(())
}

fn de_u64<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_u64_2(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(1.0), Rule::Le(200.0)])?;
    Ok(())
}

fn de_u64_2<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_index_map_string_string(v: &mut IndexMap<String, String>) -> check::Checked {
    check::map_keys(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(128)])?;
    for x0 in v.values_mut() {
        check::text(x0, &[Rule::Max(16384)])?;
    }
    check::max_items(v.len(), 16)?;
    Ok(())
}

fn de_index_map_string_string<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<IndexMap<String, String>, D::Error> {
    let mut value = <IndexMap<String, String>>::deserialize(d)?;
    check_index_map_string_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_option_string_3_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::some(d)?;
    check_option_string_3(&mut value).map_err(D::Error::custom)?;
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

fn de_option_u64_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = de::required(d)?;
    check_option_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_option_string_5_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::required(d)?;
    check_option_string_5(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_option_string(v: &mut Option<Option<String>>) -> check::Checked {
    if let Some(x0) = v.as_mut()
        && let Some(x1) = x0.as_mut()
    {
        check::text(x1, &[Rule::Trim, Rule::NonBlank])?;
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
