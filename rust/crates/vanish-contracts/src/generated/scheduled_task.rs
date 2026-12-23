//! Types of `packages/contracts/src/scheduledTask.ts`.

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
pub enum ScheduledTaskRunStatus {
Never = "never",
Running = "running",
Succeeded = "succeeded",
Failed = "failed",
}
}

string_enum! {
pub enum ScheduledTaskSendMode {
Queue = "queue",
Auto = "auto",
}
}

string_enum! {
pub enum ScheduledTaskThreadMode {
NewThread = "new_thread",
Continue = "continue",
FreshSession = "fresh_session",
}
}

string_enum! {
pub enum ScheduledTaskWebhookDeliveryOutcome {
Accepted = "accepted",
DispatchFailed = "dispatch_failed",
Duplicate = "duplicate",
Coalesced = "coalesced",
RejectedSignature = "rejected_signature",
Disabled = "disabled",
RateLimited = "rate_limited",
Filtered = "filtered",
}
}

tagged_union! {
pub enum ScheduledTaskSchedule: "type" {
Interval(ScheduledTaskScheduleInterval) = Some("interval"),
FixedTime(ScheduledTaskScheduleFixedTime) = Some("fixed_time"),
Once(ScheduledTaskScheduleOnce) = Some("once"),
Webhook(ScheduledTaskScheduleWebhook) = Some("webhook"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTaskScheduleInterval {
    pub r#type: lit::Interval,
    #[serde(deserialize_with = "de_u64")]
    pub every_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTaskScheduleFixedTime {
    pub r#type: lit::FixedTime,
    #[serde(deserialize_with = "de_string")]
    pub time_of_day: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_u64"
    )]
    pub weekdays: Option<Vec<u64>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTaskScheduleOnce {
    pub r#type: lit::Once,
    #[serde(deserialize_with = "de_string_2")]
    pub run_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTaskScheduleWebhook {
    pub r#type: lit::Webhook,
    #[serde(deserialize_with = "de::required")]
    pub signature: Option<ScheduledTaskWebhookSignature>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dedupe: Option<ScheduledTaskScheduleWebhookDedupe>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_scheduled_task_webhook_filter"
    )]
    pub filters: Option<Vec<ScheduledTaskWebhookFilter>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTaskWebhookSignature {
    #[serde(deserialize_with = "de_string_3")]
    pub header: String,
    pub encoding: ScheduledTaskWebhookSignatureEncoding,
    pub prefix: String,
}

string_enum! {
pub enum ScheduledTaskWebhookSignatureEncoding {
Hex = "hex",
Base64 = "base64",
}
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTaskScheduleWebhookDedupe {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub replay_key: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub coalesce_key: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub coalesce_window_seconds: Option<u64>,
}

tagged_union! {
pub enum ScheduledTaskWebhookFilter: "op" {
Equals(ScheduledTaskWebhookFilterEquals) = Some("equals") | Some("notEquals") | Some("startsWith"),
In(ScheduledTaskWebhookFilterIn) = Some("in"),
Exists(ScheduledTaskWebhookFilterExists) = Some("exists"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTaskWebhookFilterEquals {
    #[serde(deserialize_with = "de_string_4")]
    pub path: String,
    pub op: ScheduledTaskWebhookFilterEqualsOp,
    pub value: String,
}

string_enum! {
pub enum ScheduledTaskWebhookFilterEqualsOp {
Equals = "equals",
NotEquals = "notEquals",
StartsWith = "startsWith",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTaskWebhookFilterIn {
    #[serde(deserialize_with = "de_string_4")]
    pub path: String,
    pub op: lit::In,
    #[serde(deserialize_with = "de_vec_string")]
    pub value: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTaskWebhookFilterExists {
    #[serde(deserialize_with = "de_string_4")]
    pub path: String,
    pub op: lit::Exists,
}

tagged_union! {
pub enum ScheduledTaskUpsertSchedule: "type" {
Interval(ScheduledTaskUpsertScheduleInterval) = Some("interval"),
FixedTime(ScheduledTaskScheduleFixedTime) = Some("fixed_time"),
Once(ScheduledTaskScheduleOnce) = Some("once"),
Webhook(Box<ScheduledTaskUpsertScheduleWebhook>) = Some("webhook"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTaskUpsertScheduleInterval {
    pub r#type: lit::Interval,
    #[serde(deserialize_with = "de_u64_2")]
    pub every_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTaskUpsertScheduleWebhook {
    pub r#type: lit::Webhook,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub signature: Option<Option<ScheduledTaskUpsertScheduleWebhookSignature>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dedupe: Option<ScheduledTaskScheduleWebhookDedupe>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_scheduled_task_upsert_webhook"
    )]
    pub filters: Option<Vec<ScheduledTaskUpsertWebhookFilter>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTaskUpsertScheduleWebhookSignature {
    #[serde(deserialize_with = "de_string_3")]
    pub header: String,
    pub encoding: ScheduledTaskWebhookSignatureEncoding,
    pub prefix: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub secret: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_ref: Option<SecretRef>,
}

tagged_union! {
pub enum ScheduledTaskUpsertWebhookFilter: "op" {
Equals(ScheduledTaskUpsertWebhookFilterEquals) = Some("equals") | Some("notEquals") | Some("startsWith"),
In(ScheduledTaskUpsertWebhookFilterIn) = Some("in"),
Exists(ScheduledTaskUpsertWebhookFilterExists) = Some("exists"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTaskUpsertWebhookFilterEquals {
    #[serde(deserialize_with = "de_string_5")]
    pub path: String,
    pub op: ScheduledTaskWebhookFilterEqualsOp,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTaskUpsertWebhookFilterIn {
    #[serde(deserialize_with = "de_string_5")]
    pub path: String,
    pub op: lit::In,
    #[serde(deserialize_with = "de_vec_string")]
    pub value: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTaskUpsertWebhookFilterExists {
    #[serde(deserialize_with = "de_string_5")]
    pub path: String,
    pub op: lit::Exists,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTask {
    pub id: ScheduledTaskId,
    #[serde(deserialize_with = "de_string_3")]
    pub title: String,
    #[serde(deserialize_with = "de_string_3")]
    pub prompt: String,
    pub enabled: bool,
    pub schedule: ScheduledTaskSchedule,
    pub project_id: ProjectId,
    #[serde(deserialize_with = "de::required")]
    pub thread_id: Option<ThreadId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_mode: Option<ScheduledTaskThreadMode>,
    #[serde(
        default = "default_scheduled_task_send_mode",
        deserialize_with = "de_null_default_scheduled_task_send_mode"
    )]
    pub send_mode: ScheduledTaskSendMode,
    pub workspace_strategy: OrchestrationV2ThreadLaunchWorkspaceStrategy,
    pub model_selection: ModelSelection,
    pub runtime_mode: RuntimeMode,
    pub interaction_mode: ProviderInteractionMode,
    pub created_by: OrchestrationV2Actor,
    pub creation_source: OrchestrationV2CreationSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_from: Option<OrchestrationV2ThreadReference>,
    pub created_at: String,
    pub updated_at: String,
    #[serde(deserialize_with = "de::required")]
    pub next_run_at: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub last_run_at: Option<String>,
    pub last_run_status: ScheduledTaskRunStatus,
    #[serde(deserialize_with = "de::required")]
    pub last_run_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_run_queued: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_run_in_progress: Option<bool>,
    #[serde(deserialize_with = "de_u64_3")]
    pub run_count: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub gate_script: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webhook: Option<ScheduledTaskWebhookEndpoint>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub blocked_by_policy: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTaskWebhookEndpoint {
    #[serde(deserialize_with = "de_string_3")]
    pub path: String,
    pub has_secret: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTaskDeleteInput {
    pub id: ScheduledTaskId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTaskDeleteResult {
    pub id: ScheduledTaskId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTaskError {
    #[serde(rename = "_tag")]
    pub tag: lit::ScheduledTaskError,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<ScheduledTaskId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub cause: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTaskGetWebhookDeliveryInput {
    pub id: ScheduledTaskId,
    pub delivery_id: ScheduledTaskWebhookDeliveryId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accept_any_outcome: Option<bool>,
}

text_newtype!(
    ScheduledTaskWebhookDeliveryId,
    &[Rule::Trim, Rule::NonBlank]
);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTaskGetWebhookDeliveryResult {
    pub delivery: ScheduledTaskWebhookDelivery,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTaskWebhookDelivery {
    pub id: ScheduledTaskWebhookDeliveryId,
    pub task_id: ScheduledTaskId,
    pub received_at: String,
    #[serde(deserialize_with = "de_string_3")]
    pub method: String,
    #[serde(deserialize_with = "de::required")]
    pub content_type: Option<String>,
    #[serde(deserialize_with = "de_u64_3")]
    pub body_bytes: u64,
    pub outcome: String,
    pub signature_verified: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_window: Option<bool>,
    pub missing_fields: Vec<String>,
    #[serde(deserialize_with = "de::required")]
    pub error: Option<String>,
    pub query: String,
    pub headers: IndexMap<String, String>,
    pub body: String,
    pub body_truncated: bool,
    #[serde(deserialize_with = "de::required")]
    pub rendered_prompt: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ScheduledTaskListInput {}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTaskListResult {
    #[serde(deserialize_with = "de_plain_vec_scheduled_task")]
    pub tasks: Vec<ScheduledTask>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub time_zone: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTaskListWebhookDeliveriesInput {
    pub id: ScheduledTaskId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accept_any_outcome: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTaskListWebhookDeliveriesResult {
    pub deliveries: Vec<ScheduledTaskWebhookDeliverySummary>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTaskWebhookDeliverySummary {
    pub id: ScheduledTaskWebhookDeliveryId,
    pub task_id: ScheduledTaskId,
    pub received_at: String,
    #[serde(deserialize_with = "de_string_3")]
    pub method: String,
    #[serde(deserialize_with = "de::required")]
    pub content_type: Option<String>,
    #[serde(deserialize_with = "de_u64_3")]
    pub body_bytes: u64,
    pub outcome: String,
    pub signature_verified: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_window: Option<bool>,
    pub missing_fields: Vec<String>,
    #[serde(deserialize_with = "de::required")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTaskMutationResult {
    pub task: ScheduledTask,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTaskRotateWebhookTokenInput {
    pub id: ScheduledTaskId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTaskRunNowInput {
    pub id: ScheduledTaskId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTaskRunNowResult {
    pub task: ScheduledTask,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTaskSetEnabledInput {
    pub id: ScheduledTaskId,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTaskUpsertInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<ScheduledTaskId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub require_existing: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command_id: Option<CommandId>,
    #[serde(deserialize_with = "de_string_3")]
    pub title: String,
    #[serde(deserialize_with = "de_string_3")]
    pub prompt: String,
    pub enabled: bool,
    pub schedule: ScheduledTaskUpsertSchedule,
    pub project_id: ProjectId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub thread_id: Option<Option<ThreadId>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unbind_thread: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_mode: Option<ScheduledTaskThreadMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub send_mode: Option<ScheduledTaskSendMode>,
    pub workspace_strategy: OrchestrationV2ThreadLaunchWorkspaceStrategy,
    pub model_selection: ModelSelection,
    pub runtime_mode: RuntimeMode,
    pub interaction_mode: ProviderInteractionMode,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_string"
    )]
    pub gate_script: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_by: Option<OrchestrationV2Actor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub creation_source: Option<OrchestrationV2CreationSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_from: Option<OrchestrationV2ThreadReference>,
}

fn check_u64(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Gt(0.0)])?;
    Ok(())
}

fn de_u64<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string(v: &mut String) -> check::Checked {
    check::text(
        v,
        &[
            Rule::Trim,
            Rule::NonBlank,
            Rule::Pattern("^([01]?[0-9]|2[0-3]):([0-5][0-9])$"),
        ],
    )?;
    Ok(())
}

fn de_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_vec_u64(v: &mut Option<Vec<u64>>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        for x1 in x0.iter_mut() {
            check::int(*x1, &[Rule::SafeInt, Rule::Ge(0.0), Rule::Le(6.0)])?;
        }
    }
    Ok(())
}

fn de_option_vec_u64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<u64>>, D::Error> {
    let mut value = <Option<Vec<u64>>>::deserialize(d)?;
    check_option_vec_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_2(v: &mut String) -> check::Checked {
    check::text(
        v,
        &[
            Rule::Trim,
            Rule::NonBlank,
            Rule::Custom(custom::iso_with_offset),
        ],
    )?;
    Ok(())
}

fn de_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_vec_scheduled_task_webhook_filter(
    v: &mut Option<Vec<ScheduledTaskWebhookFilter>>,
) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::max_items(x0.len(), 16)?;
    }
    Ok(())
}

fn de_option_vec_scheduled_task_webhook_filter<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<ScheduledTaskWebhookFilter>>, D::Error> {
    let mut value = <Option<Vec<ScheduledTaskWebhookFilter>>>::deserialize(d)?;
    check_option_vec_scheduled_task_webhook_filter(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_3(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank])?;
    Ok(())
}

fn de_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Custom(custom::webhook_dedupe_template)])?;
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
        check::int(*x0, &[Rule::SafeInt, Rule::Ge(10.0), Rule::Le(3600.0)])?;
    }
    Ok(())
}

fn de_option_u64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = <Option<u64>>::deserialize(d)?;
    check_option_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_4(v: &mut String) -> check::Checked {
    check::text(
        v,
        &[
            Rule::Trim,
            Rule::NonBlank,
            Rule::Pattern("^(body|headers|query)(\\.|$)"),
        ],
    )?;
    Ok(())
}

fn de_string_4<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_vec_string(v: &mut [String]) -> check::Checked {
    check::min_items(v.len(), 1)?;
    for x0 in v.iter_mut() {
        check::text(
            x0,
            &[Rule::Pattern(
                "^[^,\\t\\n\\x0B\\x0C\\r \\x{a0}\\x{1680}\\x{2000}-\\x{200a}\\x{2028}\\x{2029}\\x{202f}\\x{205f}\\x{3000}\\x{feff}](?:[^,]*[^,\\t\\n\\x0B\\x0C\\r \\x{a0}\\x{1680}\\x{2000}-\\x{200a}\\x{2028}\\x{2029}\\x{202f}\\x{205f}\\x{3000}\\x{feff}])?$",
            )],
        )?;
    }
    Ok(())
}

fn de_vec_string<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    let mut value = <Vec<String>>::deserialize(d)?;
    check_vec_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_u64_2(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Gt(0.0), Rule::Ge(60000.0)])?;
    Ok(())
}

fn de_u64_2<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_vec_scheduled_task_upsert_webhook(
    v: &mut Option<Vec<ScheduledTaskUpsertWebhookFilter>>,
) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::max_items(x0.len(), 16)?;
    }
    Ok(())
}

fn de_option_vec_scheduled_task_upsert_webhook<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<ScheduledTaskUpsertWebhookFilter>>, D::Error> {
    let mut value = <Option<Vec<ScheduledTaskUpsertWebhookFilter>>>::deserialize(d)?;
    check_option_vec_scheduled_task_upsert_webhook(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_2(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank])?;
    }
    Ok(())
}

fn de_option_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_5(v: &mut String) -> check::Checked {
    check::text(
        v,
        &[
            Rule::Trim,
            Rule::NonBlank,
            Rule::Pattern(
                "^(body|headers|query)(\\.[\\t\\n\\x0B\\x0C\\r \\x{a0}\\x{1680}\\x{2000}-\\x{200a}\\x{2028}\\x{2029}\\x{202f}\\x{205f}\\x{3000}\\x{feff}]*[^.\\t\\n\\x0B\\x0C\\r \\x{a0}\\x{1680}\\x{2000}-\\x{200a}\\x{2028}\\x{2029}\\x{202f}\\x{205f}\\x{3000}\\x{feff}][^.]*)*$",
            ),
        ],
    )?;
    Ok(())
}

fn de_string_5<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_5(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn default_scheduled_task_send_mode() -> ScheduledTaskSendMode {
    ScheduledTaskSendMode::Queue
}

fn de_null_default_scheduled_task_send_mode<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<ScheduledTaskSendMode, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_else(default_scheduled_task_send_mode))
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

fn de_plain_vec_scheduled_task<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<ScheduledTask>, D::Error> {
    Ok(<de::Readable<ScheduledTask>>::deserialize(d)?.0)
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
