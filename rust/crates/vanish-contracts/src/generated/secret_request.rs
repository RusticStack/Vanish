//! Types of `packages/contracts/src/secretRequest.ts`.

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
pub enum SecretRequestFailureReason {
LoadFailed = "load_failed",
NotFound = "not_found",
AlreadyAnswered = "already_answered",
FieldsMismatch = "fields_mismatch",
AgentStopped = "agent_stopped",
StoreFailed = "store_failed",
ReferenceUnreadable = "reference_unreadable",
RecordFailed = "record_failed",
InvalidRef = "invalid_ref",
ReadFailed = "read_failed",
RefUnavailable = "ref_unavailable",
RefExpired = "ref_expired",
ConsumeFailed = "consume_failed",
NotAFileRequest = "not_a_file_request",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretRequestAnswerInput {
    pub thread_id: ThreadId,
    pub turn_item_id: TurnItemId,
    pub answer: SecretRequestAnswerInputAnswer,
}

tagged_union! {
pub enum SecretRequestAnswerInputAnswer: "type" {
Save(SecretRequestAnswerInputAnswerSave) = Some("save"),
Save2(SecretRequestAnswerInputAnswerSave2) = Some("save"),
Decline(SecretRequestAnswerInputAnswerDecline) = Some("decline"),
Reference(SecretRequestAnswerInputAnswerReference) = Some("reference"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretRequestAnswerInputAnswerSave {
    pub r#type: lit::Save,
    #[serde(deserialize_with = "de_string")]
    pub secret: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretRequestAnswerInputAnswerSave2 {
    pub r#type: lit::Save,
    #[serde(deserialize_with = "de_index_map_string_string")]
    pub values: IndexMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretRequestAnswerInputAnswerDecline {
    pub r#type: lit::Decline,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretRequestAnswerInputAnswerReference {
    pub r#type: lit::Reference,
    pub reference: SecretReference,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretRequestError {
    #[serde(rename = "_tag")]
    pub tag: lit::SecretRequestError,
    pub reason: SecretRequestFailureReason,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub provider: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub cause: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SecretStorePastedInput {
    Value(SecretStorePastedInputValue),
    Reference(SecretStorePastedInputReference),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretStorePastedInputValue {
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de_string_2")]
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretStorePastedInputReference {
    pub thread_id: ThreadId,
    pub reference: SecretReference,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretStorePastedResult {
    pub file: String,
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

fn check_index_map_string_string(v: &mut IndexMap<String, String>) -> check::Checked {
    for x0 in v.values_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank])?;
    }
    Ok(())
}

fn de_index_map_string_string<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<IndexMap<String, String>, D::Error> {
    let mut value = <IndexMap<String, String>>::deserialize(d)?;
    check_index_map_string_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_2(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(4096)])?;
    Ok(())
}

fn de_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}
