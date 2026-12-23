//! Types of `packages/contracts/src/peerLink.ts`.

use serde::{Serialize, Deserialize, Deserializer};
use serde::de::Error as _;
use serde_json::Value;
#[allow(unused_imports)]
use crate::*;
use crate::check::{self, Rule};
use crate::de;
use crate::lit;

string_enum! {
pub enum PeerLinkRequestFailureReason {
LoadFailed = "load_failed",
NotFound = "not_found",
AlreadyAnswered = "already_answered",
RecordFailed = "record_failed",
}
}

string_enum! {
pub enum PeerLinkStatus {
Reachable = "reachable",
Unreachable = "unreachable",
Expired = "expired",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerLink {
pub environment_id: EnvironmentId,
pub label: String,
#[serde(deserialize_with = "de_vec_string")]
pub urls: Vec<String>,
pub access: AuthMcpClientAccess,
pub linked_at: DateTimeUtc,
pub expires_at: DateTimeUtc,
#[serde(deserialize_with = "de::required")]
pub last_reached_at: Option<DateTimeUtc>,
#[serde(deserialize_with = "de::required")]
pub last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerLinkClientPairingCredential {
#[serde(deserialize_with = "de_string")]
pub credential: String,
pub expires_at: DateTimeUtc,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerLinkClientPairingInput {
pub environment_id: EnvironmentId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerLinkClientPairingRequest {
pub scopes: Vec<AuthEnvironmentScope>,
#[serde(deserialize_with = "de_string")]
pub client_label: String,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub link: Option<PeerLinkClientPairingRequestLink>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerLinkClientPairingRequestLink {
pub access: AuthMcpClientAccess,
}

tagged_union! {
pub enum PeerLinkClientPairingResult: "type" {
Credential(PeerLinkClientPairingResultCredential) = Some("credential"),
Unsupported(PeerLinkClientPairingResultUnsupported) = Some("unsupported"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerLinkClientPairingResultCredential {
pub r#type: lit::Credential,
pub environment_id: EnvironmentId,
pub label: String,
#[serde(deserialize_with = "de_vec_string")]
pub urls: Vec<String>,
#[serde(deserialize_with = "de_string")]
pub credential: String,
pub expires_at: DateTimeUtc,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerLinkClientPairingResultUnsupported {
pub r#type: lit::Unsupported,
pub environment_id: EnvironmentId,
pub label: String,
#[serde(deserialize_with = "de_vec_string")]
pub urls: Vec<String>,
pub reason: PeerLinkClientPairingResultUnsupportedReason,
}

string_enum! {
pub enum PeerLinkClientPairingResultUnsupportedReason {
LinkAccess = "link_access",
Version = "version",
Refused = "refused",
Unreachable = "unreachable",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerLinkCreateInput {
#[serde(deserialize_with = "de_string")]
pub url: String,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de_option_vec_string")]
pub alternate_urls: Option<Vec<String>>,
#[serde(deserialize_with = "de_string")]
pub pairing_code: String,
pub access: AuthMcpClientAccess,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub expected_environment_id: Option<EnvironmentId>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de_option_string")]
pub expected_label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerLinkError {
#[serde(rename = "_tag")]
pub tag: lit::PeerLinkError,
pub reason: PeerLinkErrorReason,
pub message: String,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub answered_as: Option<String>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub cause: Option<Value>,
}

string_enum! {
pub enum PeerLinkErrorReason {
Unreachable = "unreachable",
NotAt3Environment = "not_a_t3_environment",
Incompatible = "incompatible",
SelfValue = "self",
PairingRejected = "pairing_rejected",
Expired = "expired",
UnknownLink = "unknown_link",
Storage = "storage",
Disabled = "disabled",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerLinkLinkPairingInput {
pub environment_id: EnvironmentId,
pub access: AuthMcpClientAccess,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerLinkName {
pub environment_id: EnvironmentId,
pub label: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerLinkRemoveInput {
pub environment_id: EnvironmentId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerLinkRemoveResult {
pub removed: bool,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub ended_there: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerLinkRequestAnswerInput {
pub thread_id: ThreadId,
pub turn_item_id: TurnItemId,
pub answer: PeerLinkRequestAnswerInputAnswer,
}

tagged_union! {
pub enum PeerLinkRequestAnswerInputAnswer: "type" {
Link(PeerLinkRequestAnswerInputAnswerLink) = Some("link"),
UseExisting(PeerLinkRequestAnswerInputAnswerUseExisting) = Some("use-existing"),
Decline(PeerLinkRequestAnswerInputAnswerDecline) = Some("decline"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerLinkRequestAnswerInputAnswerLink {
pub r#type: lit::Link,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub environment_id: Option<EnvironmentId>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de_option_string")]
pub label: Option<String>,
#[serde(deserialize_with = "de_vec_string_2")]
pub urls: Vec<String>,
pub access: AuthMcpClientAccess,
#[serde(deserialize_with = "de_string")]
pub pairing_code: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerLinkRequestAnswerInputAnswerUseExisting {
pub r#type: lit::UseExisting,
pub environment_id: EnvironmentId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerLinkRequestAnswerInputAnswerDecline {
pub r#type: lit::Decline,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerLinkRequestError {
#[serde(rename = "_tag")]
pub tag: lit::PeerLinkRequestError,
pub reason: PeerLinkRequestFailureReason,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub cause: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerLinkSubscribeThreadInput {
pub environment_id: EnvironmentId,
pub thread_id: ThreadId,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de_option_option_string")]
pub if_snapshot_matches: Option<Option<String>>,
#[serde(default, skip_serializing_if = "Option::is_none")]
pub accept_compact_turn_items: Option<bool>,
#[serde(default, skip_serializing_if = "Option::is_none")]
pub accept_deduped_bodies: Option<bool>,
#[serde(default, skip_serializing_if = "Option::is_none")]
pub accept_text_deltas: Option<bool>,
#[serde(default, skip_serializing_if = "Option::is_none")]
pub accept_compact_item_bodies: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerLinkSummary {
pub environment_id: EnvironmentId,
pub label: String,
#[serde(deserialize_with = "de_vec_string")]
pub urls: Vec<String>,
pub access: AuthMcpClientAccess,
pub linked_at: DateTimeUtc,
pub expires_at: DateTimeUtc,
#[serde(deserialize_with = "de::required")]
pub last_reached_at: Option<DateTimeUtc>,
#[serde(deserialize_with = "de::required")]
pub last_error: Option<String>,
pub status: PeerLinkStatus,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerLinkThreadHistoryInput {
pub environment_id: EnvironmentId,
pub thread_id: ThreadId,
#[serde(deserialize_with = "de_string")]
pub cursor: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerLinkThreadInput {
pub environment_id: EnvironmentId,
pub thread_id: ThreadId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerLinkThreadItemInput {
pub environment_id: EnvironmentId,
pub thread_id: ThreadId,
pub item_id: TurnItemId,
#[serde(default, skip_serializing_if = "Option::is_none")]
pub revision: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerLinkThreadReadError {
#[serde(rename = "_tag")]
pub tag: lit::PeerLinkThreadReadError,
pub reason: PeerLinkThreadReadErrorReason,
#[serde(deserialize_with = "de::required")]
pub label: Option<String>,
pub message: String,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub cause: Option<Value>,
}

string_enum! {
pub enum PeerLinkThreadReadErrorReason {
Disabled = "disabled",
UnknownLink = "unknown_link",
Expired = "expired",
Rejected = "rejected",
Unreachable = "unreachable",
ThreadNotFound = "thread_not_found",
Incompatible = "incompatible",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadHandoffError {
#[serde(rename = "_tag")]
pub tag: lit::ThreadHandoffError,
pub reason: ThreadHandoffErrorReason,
pub message: String,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub cause: Option<Value>,
}

string_enum! {
pub enum ThreadHandoffErrorReason {
NotFound = "not_found",
Refused = "refused",
Failed = "failed",
ProjectRequired = "project_required",
}
}

fn check_vec_string(v: &mut Vec<String>) -> check::Checked {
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

fn check_string(v: &mut String) -> check::Checked {
check::text(v, &[Rule::Trim, Rule::NonBlank])?;
Ok(())
}

fn de_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
let mut value = <String>::deserialize(d)?;
check_string(&mut value).map_err(D::Error::custom)?;
Ok(value)
}

fn check_option_vec_string(v: &mut Option<Vec<String>>) -> check::Checked {
if let Some(x0) = v.as_mut() {
for x1 in x0.iter_mut() {
check::text(x1, &[Rule::Trim, Rule::NonBlank])?;
}
}
Ok(())
}

fn de_option_vec_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<String>>, D::Error> {
let mut value = de::some(d)?;
check_option_vec_string(&mut value).map_err(D::Error::custom)?;
Ok(value)
}

fn check_option_string(v: &mut Option<String>) -> check::Checked {
if let Some(x0) = v.as_mut() {
check::text(x0, &[Rule::Trim, Rule::NonBlank])?;
}
Ok(())
}

fn de_option_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
let mut value = de::some(d)?;
check_option_string(&mut value).map_err(D::Error::custom)?;
Ok(value)
}

fn check_vec_string_2(v: &mut Vec<String>) -> check::Checked {
check::min_items(v.len(), 1)?;
for x0 in v.iter_mut() {
check::text(x0, &[Rule::Trim, Rule::NonBlank])?;
}
Ok(())
}

fn de_vec_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
let mut value = <Vec<String>>::deserialize(d)?;
check_vec_string_2(&mut value).map_err(D::Error::custom)?;
Ok(value)
}

fn check_option_option_string(v: &mut Option<Option<String>>) -> check::Checked {
if let Some(x0) = v.as_mut() {
if let Some(x1) = x0.as_mut() {
check::text(x1, &[Rule::Pattern("^[a-f0-9]{64}$")])?;
}
}
Ok(())
}

fn de_option_option_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Option<String>>, D::Error> {
let mut value = de::some(d)?;
check_option_option_string(&mut value).map_err(D::Error::custom)?;
Ok(value)
}
