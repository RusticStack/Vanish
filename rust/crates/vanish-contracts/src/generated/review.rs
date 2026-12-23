//! Types of `packages/contracts/src/review.ts`.

use crate::check::{self, Rule};
use crate::de;
use crate::json;
#[allow(unused_imports)]
use crate::*;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

string_enum! {
pub enum ReviewDiffChangeType {
Change = "change",
RenamePure = "rename-pure",
RenameChanged = "rename-changed",
New = "new",
Deleted = "deleted",
}
}

string_enum! {
pub enum ReviewDiffPreviewSourceKind {
WorkingTree = "working-tree",
BranchRange = "branch-range",
Commit = "commit",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewBranchCommitsInput {
    #[serde(deserialize_with = "de_string")]
    pub cwd: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub base_ref: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewBranchCommitsResult {
    pub commits: Vec<ReviewBranchCommitsResultCommitsItem>,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewBranchCommitsResultCommitsItem {
    pub sha: String,
    pub subject: String,
    pub committed_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewDiffFileContentsInput {
    #[serde(deserialize_with = "de_string")]
    pub cwd: String,
    pub source_kind: ReviewDiffPreviewSourceKind,
    pub change_type: ReviewDiffChangeType,
    #[serde(deserialize_with = "de_option_string_2")]
    pub base_ref: Option<String>,
    #[serde(deserialize_with = "de_option_string_2")]
    pub head_ref: Option<String>,
    #[serde(deserialize_with = "de_string_2")]
    pub old_path: String,
    #[serde(deserialize_with = "de_string_2")]
    pub new_path: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewDiffFileContentsResult {
    pub old_contents: String,
    pub new_contents: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewDiffFileStat {
    pub path: String,
    #[serde(deserialize_with = "de::required")]
    pub previous_path: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub change_type: Option<ReviewDiffChangeType>,
    #[serde(serialize_with = "json::numbers")]
    pub additions: f64,
    #[serde(serialize_with = "json::numbers")]
    pub deletions: f64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2_2"
    )]
    pub fingerprint: Option<String>,
}

tagged_union! {
pub enum ReviewDiffPreviewError: "_tag" {
VcsError(VcsError) = Some("VcsCheckpointStorageError") | Some("VcsProcessSpawnError") | Some("VcsProcessExitError") | Some("VcsProcessTimeoutError") | Some("VcsProcessStdinWriteError") | Some("VcsProcessOutputReadError") | Some("VcsProcessOutputLimitError") | Some("VcsProcessMissingExitCodeError") | Some("VcsRepositoryDetectionError") | Some("VcsUnsupportedOperationError"),
GitCommandError(GitCommandError) = Some("GitCommandError"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewDiffPreviewInput {
    #[serde(deserialize_with = "de_string")]
    pub cwd: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub base_ref: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_3"
    )]
    pub merge_base: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2_3"
    )]
    pub commit_sha: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub ignore_whitespace: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub source_kind: Option<ReviewDiffPreviewInputSourceKind>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub tracked_only: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub completion_token: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub completion_delta: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub include_file_fingerprints: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub metadata_only: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub file: Option<ReviewDiffPreviewInputFile>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_review_diff_preview_input_fil"
    )]
    pub files: Option<Vec<ReviewDiffPreviewInputFile>>,
}

string_enum! {
pub enum ReviewDiffPreviewInputSourceKind {
WorkingTree = "working-tree",
BranchRange = "branch-range",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewDiffPreviewInputFile {
    #[serde(deserialize_with = "de_string_2")]
    pub path: String,
    #[serde(deserialize_with = "de_option_string_4")]
    pub previous_path: Option<String>,
    pub source_kind: ReviewDiffPreviewSourceKind,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub change_type: Option<ReviewDiffChangeType>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewDiffPreviewResult {
    #[serde(deserialize_with = "de_string")]
    pub cwd: String,
    pub generated_at: DateTimeUtc,
    pub sources: Vec<ReviewDiffPreviewSource>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub incomplete: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub completion_token: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub completion_mode: Option<ReviewDiffPreviewResultCompletionMode>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewDiffPreviewSource {
    #[serde(deserialize_with = "de_string_3")]
    pub id: String,
    pub kind: ReviewDiffPreviewSourceKind,
    #[serde(deserialize_with = "de_string_3")]
    pub title: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2_2"
    )]
    pub commit_subject: Option<String>,
    #[serde(deserialize_with = "de_option_string_2")]
    pub base_ref: Option<String>,
    #[serde(deserialize_with = "de_option_string_2")]
    pub head_ref: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_3"
    )]
    pub merge_base: Option<String>,
    pub diff: String,
    #[serde(deserialize_with = "de_string_3")]
    pub diff_hash: String,
    pub truncated: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub patches_deferred: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub files: Option<Vec<ReviewDiffFileStat>>,
}

string_enum! {
pub enum ReviewDiffPreviewResultCompletionMode {
Unchanged = "unchanged",
AppendFiles = "append-files",
}
}

fn check_string(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::NonBlank])?;
    Ok(())
}

fn de_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::TrimAscii, Rule::NonBlank])?;
    }
    Ok(())
}

fn de_option_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_option_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::required(d)?;
    check_option_string(&mut value).map_err(D::Error::custom)?;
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

fn check_option_string_2(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank])?;
    }
    Ok(())
}

fn de_option_string_2_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::some(d)?;
    check_option_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_3(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Pattern("^(?:[0-9a-f]{40}|[0-9a-f]{64}|HEAD)$")])?;
    }
    Ok(())
}

fn de_option_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::some(d)?;
    check_option_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_option_string_2_3<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_vec_review_diff_preview_input_fil(
    v: &mut Option<Vec<ReviewDiffPreviewInputFile>>,
) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::min_items(x0.len(), 1)?;
        check::max_items(x0.len(), 32)?;
    }
    Ok(())
}

fn de_option_vec_review_diff_preview_input_fil<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<ReviewDiffPreviewInputFile>>, D::Error> {
    let mut value = de::some(d)?;
    check_option_vec_review_diff_preview_input_fil(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_4(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Min(1)])?;
    }
    Ok(())
}

fn de_option_string_4<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::required(d)?;
    check_option_string_4(&mut value).map_err(D::Error::custom)?;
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
