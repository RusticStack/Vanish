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
pub enum UsageCostSource {
ProviderReported = "providerReported",
ModelPriced = "modelPriced",
Unpriced = "unpriced",
}
}

string_enum! {
pub enum UsagePricingStatus {
Fresh = "fresh",
Cached = "cached",
Unavailable = "unavailable",
}
}

string_enum! {
pub enum UsageProviderKind {
Claude = "claude",
Codex = "codex",
Antigravity = "antigravity",
}
}

string_enum! {
pub enum UsageResolution {
Day = "day",
Hour = "hour",
}
}

string_enum! {
pub enum UsageSourceStatus {
Ok = "ok",
Missing = "missing",
Partial = "partial",
Failed = "failed",
}
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct UsageModelFilter {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub include: Option<Vec<UsageModelSelector>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exclude: Option<Vec<UsageModelSelector>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct UsageModelSelector {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub provider: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub model: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct UsageAccessRequest {
    pub instance_id: ProviderInstanceId,
    pub driver: ProviderDriverKind,
    pub provider: UsageProviderKind,
    #[serde(deserialize_with = "de_vec_string")]
    pub paths: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct UsageBucket {
    pub day: UsageDay,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub hour_start: Option<String>,
    pub provider: UsageProviderKind,
    #[serde(deserialize_with = "de_string")]
    pub model: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub source_path: Option<String>,
    pub totals: UsageTokenTotals,
    #[serde(serialize_with = "json::numbers")]
    pub cost_usd: f64,
    #[serde(serialize_with = "json::numbers")]
    pub cache_savings_usd: f64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub priced_cached_input_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category_cost_usd: Option<UsageCategoryCost>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "json::numbers"
    )]
    pub fast_cost_usd: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "json::numbers"
    )]
    pub ultrafast_cost_usd: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "json::numbers"
    )]
    pub speed_premium_usd: Option<f64>,
    pub cost_source: UsageCostSource,
    #[serde(deserialize_with = "de_u64")]
    pub records: u64,
    #[serde(deserialize_with = "de_u64")]
    pub unpriced_records: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub unpriced_tokens: Option<u64>,
    #[serde(deserialize_with = "de_u64")]
    pub sessions: u64,
}

text_newtype!(
    UsageDay,
    &[
        Rule::Trim,
        Rule::NonBlank,
        Rule::Pattern("^[0-9]{4}-[0-9]{2}-[0-9]{2}$")
    ]
);

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct UsageTokenTotals {
    #[serde(deserialize_with = "de_u64")]
    pub uncached_input_tokens: u64,
    #[serde(deserialize_with = "de_u64")]
    pub cached_input_tokens: u64,
    #[serde(deserialize_with = "de_u64")]
    pub cache_creation_tokens: u64,
    #[serde(deserialize_with = "de_u64")]
    pub output_tokens: u64,
    #[serde(deserialize_with = "de_u64")]
    pub reasoning_tokens: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct UsageCategoryCost {
    #[serde(serialize_with = "json::numbers")]
    pub input: f64,
    #[serde(serialize_with = "json::numbers")]
    pub cache_read: f64,
    #[serde(serialize_with = "json::numbers")]
    pub cache_write: f64,
    #[serde(serialize_with = "json::numbers")]
    pub output: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct UsagePricing {
    pub status: UsagePricingStatus,
    #[serde(deserialize_with = "de_string")]
    pub source: String,
    #[serde(deserialize_with = "de::required")]
    pub fetched_at: Option<String>,
    #[serde(deserialize_with = "de_u64")]
    pub known_models: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct UsageReadError {
    #[serde(rename = "_tag")]
    pub tag: lit::UsageReadError,
    pub reason: UsageReadErrorReason,
    #[serde(deserialize_with = "de_string")]
    pub detail: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub cause: Option<Value>,
}

string_enum! {
pub enum UsageReadErrorReason {
ScanFailed = "scanFailed",
InvalidWindow = "invalidWindow",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct UsageSource {
    pub fingerprint: UsageSourceFingerprint,
    pub status: UsageSourceStatus,
    #[serde(deserialize_with = "de_u64")]
    pub scanned_files: u64,
    #[serde(deserialize_with = "de_u64")]
    pub skipped_files: u64,
    #[serde(deserialize_with = "de_u64")]
    pub malformed_records: u64,
    #[serde(deserialize_with = "de_u64")]
    pub distinct_sessions: u64,
    #[serde(deserialize_with = "de_option_string_3")]
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct UsageSourceFingerprint {
    #[serde(deserialize_with = "de_string")]
    pub host_id: String,
    pub provider: UsageProviderKind,
    #[serde(deserialize_with = "de_string_2")]
    pub resolved_home_path: String,
    pub volume_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct UsageSummary {
    #[serde(serialize_with = "json::numbers")]
    pub contract_version: f64,
    pub read_at: String,
    #[serde(deserialize_with = "de_string")]
    pub time_zone: String,
    pub since_day: UsageDay,
    pub until_day: UsageDay,
    #[serde(deserialize_with = "de_plain_vec_usage_bucket")]
    pub buckets: Vec<UsageBucket>,
    #[serde(deserialize_with = "de_plain_vec_usage_source")]
    pub sources: Vec<UsageSource>,
    pub pricing: UsagePricing,
    #[serde(deserialize_with = "de_u64")]
    pub scan_duration_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_filter: Option<UsageModelFilter>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_plain_opt_option_vec_usage_access_request"
    )]
    pub access_requests: Option<Vec<UsageAccessRequest>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_modified: Option<lit::True>,
    /// Asked for with `by_thread`. What no chat here used is missing.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_plain_opt_option_vec_usage_thread"
    )]
    pub threads: Option<Vec<UsageThread>>,
}

/// What a chat and its subagents used.
#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct UsageThread {
    pub thread_id: ThreadId,
    pub title: String,
    pub models: Vec<UsageThreadModel>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct UsageThreadModel {
    pub provider: UsageProviderKind,
    #[serde(deserialize_with = "de_string")]
    pub model: String,
    pub totals: UsageTokenTotals,
    #[serde(serialize_with = "json::numbers")]
    pub cost_usd: f64,
    #[serde(deserialize_with = "de_u64")]
    pub records: u64,
    #[serde(deserialize_with = "de_u64")]
    pub unpriced_records: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct UsageThreadInput {
    pub thread_id: ThreadId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct UsageSummaryInput {
    pub since_day: UsageDay,
    pub until_day: UsageDay,
    #[serde(deserialize_with = "de_string")]
    pub time_zone: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution: Option<UsageResolution>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub since_time: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub until_time: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provisional: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub max_stale_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_filter: Option<UsageModelFilter>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub if_revision: Option<String>,
    /// Also says what each chat used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by_thread: Option<bool>,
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

fn check_string(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank])?;
    Ok(())
}

fn de_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_vec_string(v: &mut [String]) -> check::Checked {
    for x0 in v.iter_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank])?;
    }
    Ok(())
}

fn de_vec_string<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    let mut value = <Vec<String>>::deserialize(d)?;
    check_vec_string(&mut value).map_err(D::Error::custom)?;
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

fn de_option_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::required(d)?;
    check_option_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_2(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::NonBlank])?;
    Ok(())
}

fn de_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_plain_vec_usage_bucket<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<UsageBucket>, D::Error> {
    Ok(<de::Readable<UsageBucket>>::deserialize(d)?.0)
}

fn de_plain_vec_usage_source<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<UsageSource>, D::Error> {
    Ok(<de::Readable<UsageSource>>::deserialize(d)?.0)
}

fn de_plain_opt_option_vec_usage_thread<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<UsageThread>>, D::Error> {
    Ok(<Option<de::Readable<UsageThread>>>::deserialize(d)?.map(|v| v.0))
}

fn de_plain_opt_option_vec_usage_access_request<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<UsageAccessRequest>>, D::Error> {
    Ok(<Option<de::Readable<UsageAccessRequest>>>::deserialize(d)?.map(|v| v.0))
}
