//! Types of `packages/contracts/src/providerUsageLimits.ts`.

use crate::check::{self, Rule};
use crate::de;
use crate::json;
use crate::lit;
#[allow(unused_imports)]
use crate::*;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

string_enum! {
pub enum ProviderConsumeResetCreditOutcome {
Reset = "reset",
NothingToReset = "nothingToReset",
NoCredit = "noCredit",
AlreadyRedeemed = "alreadyRedeemed",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HttpQuotaAccount {
    #[serde(deserialize_with = "de_string")]
    pub id: String,
    #[serde(deserialize_with = "de_string")]
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<ProviderInstanceId>,
    pub windows: Vec<HttpQuotaAccountWindowsItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HttpQuotaAccountWindowsItem {
    #[serde(deserialize_with = "de_string")]
    pub id: String,
    pub kind: HttpQuotaAccountWindowsItemKind,
    #[serde(deserialize_with = "de_string")]
    pub label: String,
    #[serde(deserialize_with = "de_f64", serialize_with = "json::numbers")]
    pub used_percent: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<String>,
}

string_enum! {
pub enum HttpQuotaAccountWindowsItemKind {
Session = "session",
Weekly = "weekly",
Monthly = "monthly",
Other = "other",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HttpQuotaResponse {
    pub version: lit::N1,
    pub accounts: Vec<HttpQuotaAccount>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderConsumeResetCreditInput {
    pub instance_id: ProviderInstanceId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub credit_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderConsumeResetCreditResult {
    pub outcome: ProviderConsumeResetCreditOutcome,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub warning: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderUsageLimitsUpdate {
    pub windows: Vec<ServerProviderUsageWindow>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerProviderUsageWindow {
    #[serde(deserialize_with = "de_string")]
    pub id: String,
    pub kind: HttpQuotaAccountWindowsItemKind,
    #[serde(deserialize_with = "de_string")]
    pub label: String,
    #[serde(deserialize_with = "de_f64", serialize_with = "json::numbers")]
    pub used_percent: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub window_duration_mins: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerProviderResetCredits {
    #[serde(deserialize_with = "de_u64")]
    pub available_count: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_expires_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerProviderUsageLimits {
    pub checked_at: String,
    #[serde(deserialize_with = "de_plain_vec_server_provider_usage_window")]
    pub windows: Vec<ServerProviderUsageWindow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zero_spend_cap: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub credential_fingerprint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset_credits: Option<ServerProviderResetCredits>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_usage: Option<ServerProviderUsageLimitsExternalUsage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs_usage_access: Option<lit::True>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable: Option<ServerProviderUsageLimitsUnavailable>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerProviderUsageLimitsExternalUsage {
    #[serde(deserialize_with = "de_string")]
    pub label: String,
    #[serde(deserialize_with = "de_string")]
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerProviderUsageLimitsUnavailable {
    pub reason: ServerProviderUsageLimitsUnavailableReason,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub message: Option<String>,
}

string_enum! {
pub enum ServerProviderUsageLimitsUnavailableReason {
Unsupported = "unsupported",
ProbeFailed = "probeFailed",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageLimitSourceSnapshot {
    pub id: UsageLimitSourceId,
    pub kind: lit::Http,
    #[serde(deserialize_with = "de_string")]
    pub label: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub endpoint: Option<String>,
    pub checked_at: String,
    pub accounts: NoHubAccounts,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_plain_opt_option_vec_http_quota_account"
    )]
    pub quota_accounts: Option<Vec<HttpQuotaAccount>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageLimitsReport {
    pub created_at: String,
    pub accounts: Vec<UsageLimitsReportAccountsItem>,
    pub notices: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageLimitsReportAccountsItem {
    #[serde(deserialize_with = "de_string")]
    pub id: String,
    pub driver: ProviderDriverKind,
    #[serde(deserialize_with = "de_string")]
    pub label: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub plan: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub email: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub source_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_id: Option<ProviderInstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset_credit_input: Option<ProviderConsumeResetCreditInput>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent_color: Option<String>,
    pub limits: ServerProviderUsageLimits,
}

pub type UsageLimitSourceSnapshots = Vec<UsageLimitSourceSnapshot>;

fn check_string(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank])?;
    Ok(())
}

fn de_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_f64(v: &mut f64) -> check::Checked {
    check::num(*v, &[Rule::Ge(0.0), Rule::Le(100.0)])?;
    Ok(())
}

fn de_f64<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    let mut value = <f64>::deserialize(d)?;
    check_f64(&mut value).map_err(D::Error::custom)?;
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

fn de_plain_vec_server_provider_usage_window<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<ServerProviderUsageWindow>, D::Error> {
    Ok(<de::Readable<ServerProviderUsageWindow>>::deserialize(d)?.0)
}

fn de_plain_opt_option_vec_http_quota_account<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<HttpQuotaAccount>>, D::Error> {
    Ok(<Option<de::Readable<HttpQuotaAccount>>>::deserialize(d)?.map(|v| v.0))
}
