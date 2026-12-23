//! Types of `packages/contracts/src/sourceControl.ts`.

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
pub enum ChangeRequestState {
Open = "open",
Closed = "closed",
Merged = "merged",
}
}

string_enum! {
pub enum SourceControlCloneProtocol {
Auto = "auto",
Ssh = "ssh",
Https = "https",
}
}

string_enum! {
pub enum SourceControlDiscoveryStatus {
Available = "available",
Missing = "missing",
}
}

string_enum! {
pub enum SourceControlFailureReason {
MissingTool = "missing-tool",
Unauthenticated = "unauthenticated",
Forbidden = "forbidden",
RateLimited = "rate-limited",
NotFound = "not-found",
Unreachable = "unreachable",
Invalid = "invalid",
}
}

string_enum! {
pub enum SourceControlProviderAuthStatus {
Authenticated = "authenticated",
Unauthenticated = "unauthenticated",
Unknown = "unknown",
}
}

string_enum! {
pub enum SourceControlPublishStatus {
Pushed = "pushed",
RemoteAdded = "remote_added",
}
}

string_enum! {
pub enum SourceControlRepositoryVisibility {
Private = "private",
Public = "public",
}
}

string_enum! {
pub enum SourceControlSignInFailure {
Unsupported = "unsupported",
NotStarted = "not-started",
Cancelled = "cancelled",
Denied = "denied",
Expired = "expired",
Failed = "failed",
}
}

text_newtype!(
    SourceControlProviderKind,
    &[
        Rule::Trim,
        Rule::NonBlank,
        Rule::Max(64),
        Rule::Pattern("^[a-z][a-z0-9-]*$")
    ]
);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceControlProviderError {
    #[serde(rename = "_tag")]
    pub tag: lit::SourceControlProviderError,
    pub provider: SourceControlProviderKind,
    pub operation: String,
    pub cwd: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<SourceControlFailureReason>,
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
pub struct SourceControlProviderInfo {
    pub kind: SourceControlProviderKind,
    #[serde(deserialize_with = "de_string")]
    pub name: String,
    pub base_url: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeRequest {
    pub provider: SourceControlProviderKind,
    #[serde(deserialize_with = "de_u64")]
    pub number: u64,
    #[serde(deserialize_with = "de_string")]
    pub title: String,
    pub url: String,
    #[serde(deserialize_with = "de_string_2")]
    pub base_ref_name: String,
    #[serde(deserialize_with = "de_string_2")]
    pub head_ref_name: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub head_sha: Option<String>,
    pub state: ChangeRequestState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_draft: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub closed_at: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub merged_at: Option<Option<String>>,
    pub updated_at: EffectOption<DateTimeUtc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_cross_repository: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_string"
    )]
    pub head_repository_name_with_owner: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_string"
    )]
    pub head_repository_owner_login: Option<Option<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceControlAppAccess {
    pub status: SourceControlAppAccessStatus,
}

string_enum! {
pub enum SourceControlAppAccessStatus {
Covered = "covered",
NotCovered = "not-covered",
SignedOut = "signed-out",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceControlAppAccessInput {
    pub provider: SourceControlProviderKind,
    #[serde(deserialize_with = "de_string")]
    pub host: String,
    #[serde(deserialize_with = "de_string")]
    pub repository: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceControlCloneRepositoryInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<SourceControlProviderKind>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub repository: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub remote_url: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub destination_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol: Option<SourceControlCloneProtocol>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceControlCloneRepositoryResult {
    #[serde(deserialize_with = "de_string")]
    pub cwd: String,
    #[serde(deserialize_with = "de_string")]
    pub remote_url: String,
    #[serde(deserialize_with = "de::required")]
    pub repository: Option<SourceControlRepositoryInfo>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceControlRepositoryInfo {
    pub provider: SourceControlProviderKind,
    #[serde(deserialize_with = "de_string")]
    pub name_with_owner: String,
    #[serde(deserialize_with = "de_string")]
    pub url: String,
    #[serde(deserialize_with = "de_string")]
    pub ssh_url: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceControlDiscoveryResult {
    pub version_control_systems: Vec<VcsDiscoveryItem>,
    pub source_control_providers: Vec<SourceControlProviderDiscoveryItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VcsDiscoveryItem {
    pub kind: VcsDriverKind,
    pub implemented: bool,
    #[serde(deserialize_with = "de_string")]
    pub label: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub executable: Option<String>,
    pub status: SourceControlDiscoveryStatus,
    #[serde(deserialize_with = "de_effect_option_string")]
    pub version: EffectOption<String>,
    #[serde(deserialize_with = "de_string")]
    pub install_hint: String,
    #[serde(deserialize_with = "de_effect_option_string")]
    pub detail: EffectOption<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceControlProviderDiscoveryItem {
    pub kind: SourceControlProviderKind,
    #[serde(deserialize_with = "de_string")]
    pub label: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub executable: Option<String>,
    pub status: SourceControlDiscoveryStatus,
    #[serde(deserialize_with = "de_effect_option_string")]
    pub version: EffectOption<String>,
    #[serde(deserialize_with = "de_string")]
    pub install_hint: String,
    #[serde(deserialize_with = "de_effect_option_string")]
    pub detail: EffectOption<String>,
    pub auth: SourceControlProviderAuth,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub app_sign_in: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceControlProviderAuth {
    pub status: SourceControlProviderAuthStatus,
    #[serde(deserialize_with = "de_effect_option_string")]
    pub account: EffectOption<String>,
    #[serde(deserialize_with = "de_effect_option_string")]
    pub host: EffectOption<String>,
    #[serde(deserialize_with = "de_effect_option_string")]
    pub detail: EffectOption<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub accounts: Option<Vec<SourceControlProviderAuthAccountsItem>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceControlProviderAuthAccountsItem {
    #[serde(deserialize_with = "de_string")]
    pub host: String,
    #[serde(deserialize_with = "de_string")]
    pub account: String,
    pub active: bool,
    pub authenticated: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub error: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub environment_variable: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceControlPublishHostInput {
    #[serde(deserialize_with = "de_string_3")]
    pub cwd: String,
    pub provider: SourceControlProviderKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceControlPublishHostResult {
    #[serde(deserialize_with = "de_option_string_3")]
    pub host: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceControlPublishRepositoryInput {
    #[serde(deserialize_with = "de_string_3")]
    pub cwd: String,
    pub provider: SourceControlProviderKind,
    #[serde(deserialize_with = "de_string")]
    pub repository: String,
    pub visibility: SourceControlRepositoryVisibility,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub expected_host: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub remote_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol: Option<SourceControlCloneProtocol>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceControlPublishRepositoryResult {
    pub repository: SourceControlRepositoryInfo,
    #[serde(deserialize_with = "de_string_2")]
    pub remote_name: String,
    #[serde(deserialize_with = "de_string")]
    pub remote_url: String,
    #[serde(deserialize_with = "de_string_2")]
    pub branch: String,
    pub status: SourceControlPublishStatus,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceControlRepositoryCloneUrls {
    #[serde(deserialize_with = "de_string")]
    pub name_with_owner: String,
    #[serde(deserialize_with = "de_string")]
    pub url: String,
    #[serde(deserialize_with = "de_string")]
    pub ssh_url: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceControlRepositoryError {
    #[serde(rename = "_tag")]
    pub tag: lit::SourceControlRepositoryError,
    pub provider: SourceControlProviderKind,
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
pub struct SourceControlRepositoryLookupInput {
    pub provider: SourceControlProviderKind,
    #[serde(deserialize_with = "de_string")]
    pub repository: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2_2"
    )]
    pub cwd: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceControlSignInError {
    #[serde(rename = "_tag")]
    pub tag: lit::SourceControlSignInError,
    pub provider: SourceControlProviderKind,
    pub host: String,
    pub reason: SourceControlSignInFailure,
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
pub struct SourceControlSignInInput {
    pub provider: SourceControlProviderKind,
    #[serde(deserialize_with = "de_string")]
    pub host: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceControlSignInPrompt {
    #[serde(deserialize_with = "de_string")]
    pub user_code: String,
    #[serde(deserialize_with = "de_string")]
    pub verification_uri: String,
    #[serde(serialize_with = "json::numbers")]
    pub expires_at: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceControlSignInResult {
    #[serde(deserialize_with = "de_string")]
    pub account: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceControlStarredInput {
    pub provider: SourceControlProviderKind,
    #[serde(deserialize_with = "de_string")]
    pub host: String,
    #[serde(deserialize_with = "de_string")]
    pub repository: String,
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

fn check_u64(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(1.0)])?;
    Ok(())
}

fn de_u64<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_2(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::TrimAscii, Rule::NonBlank])?;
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

fn check_effect_option_string(v: &mut EffectOption<String>) -> check::Checked {
    if let Some(x0) = v.0.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank])?;
    }
    Ok(())
}

fn de_effect_option_string<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<EffectOption<String>, D::Error> {
    let mut value = <EffectOption<String>>::deserialize(d)?;
    check_effect_option_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_option_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::some(d)?;
    check_option_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_3(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::NonBlank])?;
    Ok(())
}

fn de_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_option_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::required(d)?;
    check_option_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_2(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::NonBlank])?;
    }
    Ok(())
}

fn de_option_string_2_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}
