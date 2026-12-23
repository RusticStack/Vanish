//! Types of `packages/contracts/src/pullRequestReviewGuide.ts`.

use crate::check::{self, Rule};
use crate::de;
use crate::lit;
#[allow(unused_imports)]
use crate::*;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestReviewGuide {
    #[serde(deserialize_with = "de_string")]
    pub head_sha: String,
    pub generated_at: String,
    pub model_selection: ModelSelection,
    pub stops: Vec<PullRequestReviewGuideStop>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestReviewGuideStop {
    #[serde(deserialize_with = "de_string")]
    pub title: String,
    pub summary: String,
    #[serde(deserialize_with = "de::required")]
    pub attention: Option<PullRequestReviewGuideAttention>,
    pub excerpts: Vec<PullRequestReviewGuideExcerpt>,
    pub files: Vec<PullRequestReviewGuideStopFilesItem>,
    pub notes: Vec<PullRequestReviewGuideNote>,
    #[serde(deserialize_with = "de_vec_string")]
    pub questions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestReviewGuideAttention {
    pub kind: PullRequestReviewGuideAttentionKind,
    #[serde(deserialize_with = "de_string")]
    pub note: String,
}

string_enum! {
pub enum PullRequestReviewGuideAttentionKind {
Tradeoff = "tradeoff",
Contract = "contract",
Product = "product",
Risk = "risk",
Accessibility = "accessibility",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestReviewGuideExcerpt {
    #[serde(deserialize_with = "de_string_2")]
    pub path: String,
    pub side: PullRequestReviewGuideExcerptSide,
    #[serde(deserialize_with = "de_u64")]
    pub start: u64,
    #[serde(deserialize_with = "de_u64")]
    pub end: u64,
    pub caption: String,
}

string_enum! {
pub enum PullRequestReviewGuideExcerptSide {
New = "new",
Old = "old",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestReviewGuideStopFilesItem {
    #[serde(deserialize_with = "de_string_2")]
    pub path: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestReviewGuideNote {
    #[serde(deserialize_with = "de_string_2")]
    pub path: String,
    #[serde(deserialize_with = "de_u64")]
    pub line: u64,
    #[serde(deserialize_with = "de_string")]
    pub title: String,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestReviewGuideResult {
    #[serde(deserialize_with = "de::required")]
    pub guide: Option<PullRequestReviewGuide>,
    #[serde(deserialize_with = "de::required")]
    pub run: Option<PullRequestReviewGuideRun>,
    #[serde(deserialize_with = "de_option_string")]
    pub current_head_sha: Option<String>,
}

tagged_union! {
pub enum PullRequestReviewGuideRun: "_tag" {
Running(PullRequestReviewGuideRunRunning) = Some("Running"),
Failed(PullRequestReviewGuideRunFailed) = Some("Failed"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestReviewGuideRunRunning {
    #[serde(rename = "_tag")]
    pub tag: lit::Running,
    #[serde(deserialize_with = "de_string")]
    pub head_sha: String,
    pub started_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestReviewGuideRunFailed {
    #[serde(rename = "_tag")]
    pub tag: lit::Failed,
    #[serde(deserialize_with = "de_string")]
    pub head_sha: String,
    pub failed_at: String,
    #[serde(deserialize_with = "de_string")]
    pub detail: String,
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

fn check_string_2(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Min(1)])?;
    Ok(())
}

fn de_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_2(&mut value).map_err(D::Error::custom)?;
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

fn check_option_string(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank])?;
    }
    Ok(())
}

fn de_option_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::required(d)?;
    check_option_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}
