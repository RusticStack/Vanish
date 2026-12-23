//! Types of `packages/contracts/src/checkpointDiff.ts`.

use crate::check::{self, Rule};
use crate::custom;
use crate::de;
use crate::lit;
#[allow(unused_imports)]
use crate::*;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationGetFullThreadDiffError {
    #[serde(rename = "_tag")]
    pub tag: lit::OrchestrationGetFullThreadDiffError,
    #[serde(deserialize_with = "de_string")]
    pub message: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub cause: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationGetFullThreadDiffInput {
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de_u64")]
    pub to_turn_count: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub ignore_whitespace: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self")]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationGetFullThreadDiffResult {
    #[serde(deserialize_with = "de_u64")]
    pub from_turn_count: u64,
    #[serde(deserialize_with = "de_u64")]
    pub to_turn_count: u64,
    pub thread_id: ThreadId,
    pub diff: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub repositories: Option<Vec<ThreadTurnRepositoryDiff>>,
}
checked!(
    OrchestrationGetFullThreadDiffResult,
    check_orchestration_get_full_thread_diff_result
);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadTurnRepositoryDiff {
    #[serde(deserialize_with = "de_string")]
    pub name: String,
    #[serde(deserialize_with = "de_string_2")]
    pub repository_path: String,
    pub relative_path: String,
    pub diff: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationGetTurnDiffError {
    #[serde(rename = "_tag")]
    pub tag: lit::OrchestrationGetTurnDiffError,
    #[serde(deserialize_with = "de_string")]
    pub message: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub cause: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self")]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationGetTurnDiffInput {
    #[serde(deserialize_with = "de_u64")]
    pub from_turn_count: u64,
    #[serde(deserialize_with = "de_u64")]
    pub to_turn_count: u64,
    pub thread_id: ThreadId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub ignore_whitespace: Option<bool>,
}
checked!(
    OrchestrationGetTurnDiffInput,
    check_orchestration_get_turn_diff_input
);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self")]
#[serde(rename_all = "camelCase")]
pub struct TurnCountRange {
    #[serde(deserialize_with = "de_u64")]
    pub from_turn_count: u64,
    #[serde(deserialize_with = "de_u64")]
    pub to_turn_count: u64,
}
checked!(TurnCountRange, check_turn_count_range);

pub type OrchestrationGetTurnDiffResult = OrchestrationGetFullThreadDiffResult;

pub type ThreadTurnDiff = OrchestrationGetFullThreadDiffResult;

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
    check::int(*v, &[Rule::SafeInt, Rule::Ge(0.0)])?;
    Ok(())
}

fn de_u64<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_orchestration_get_full_thread_diff_result(
    v: &OrchestrationGetFullThreadDiffResult,
) -> check::Checked {
    custom::turn_count_range(v.from_turn_count, v.to_turn_count)?;
    Ok(())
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

fn check_orchestration_get_turn_diff_input(v: &OrchestrationGetTurnDiffInput) -> check::Checked {
    custom::turn_count_range(v.from_turn_count, v.to_turn_count)?;
    Ok(())
}

fn check_turn_count_range(v: &TurnCountRange) -> check::Checked {
    custom::turn_count_range(v.from_turn_count, v.to_turn_count)?;
    Ok(())
}
