//! Types of `packages/contracts/src/peerLink.ts`.

use crate::check::{self, Rule};
use crate::de;
use crate::lit;
#[allow(unused_imports)]
use crate::*;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerLinkError {
    #[serde(rename = "_tag")]
    pub tag: lit::PeerLinkError,
    pub reason: PeerLinkErrorReason,
    pub message: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub answered_as: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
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
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub ended_there: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerLinkSubscribeThreadInput {
    pub environment_id: EnvironmentId,
    pub thread_id: ThreadId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_string"
    )]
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
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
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
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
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

fn check_string(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank])?;
    Ok(())
}

fn de_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_option_string(v: &mut Option<Option<String>>) -> check::Checked {
    if let Some(x0) = v.as_mut()
        && let Some(x1) = x0.as_mut()
    {
        check::text(x1, &[Rule::Pattern("^[a-f0-9]{64}$")])?;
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
