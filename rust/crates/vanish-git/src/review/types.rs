//! The wire shapes of `packages/contracts/src/review.ts`.

use serde::{Deserialize, Deserializer, Serialize};

use crate::text::js_trim;

/// The most files one request may name.
pub const REVIEW_FILE_GROUP_LIMIT: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ChangeType {
    Change,
    RenamePure,
    RenameChanged,
    New,
    Deleted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SourceKind {
    WorkingTree,
    BranchRange,
    Commit,
}

/// An object id or `HEAD`, never an option-looking ref, since git reads it as a revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct MergeBase(String);

impl MergeBase {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for MergeBase {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        let oid = matches!(value.len(), 40 | 64)
            && value
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        if oid || value == "HEAD" {
            Ok(Self(value))
        } else {
            Err("merge base must be an object id or HEAD")
        }
    }
}

impl From<MergeBase> for String {
    fn from(value: MergeBase) -> Self {
        value.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileSelector {
    pub path: String,
    pub previous_path: Option<String>,
    pub source_kind: SourceKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change_type: Option<ChangeType>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PreviewInput {
    pub cwd: String,
    pub base_ref: Option<String>,
    /// A branch-range file read reuses its preview's merge base instead of resolving it again.
    pub merge_base: Option<MergeBase>,
    #[serde(deserialize_with = "trimmed")]
    pub commit_sha: Option<String>,
    pub ignore_whitespace: bool,
    pub source_kind: Option<SourceKind>,
    pub tracked_only: bool,
    /// From a `tracked_only` result, so the complete read adds only the untracked files.
    pub completion_token: Option<String>,
    /// Answer a completion with what changed instead of resending the tracked files.
    pub completion_delta: bool,
    /// Attach per-file content fingerprints, so patch caches survive unchanged refreshes.
    pub include_file_fingerprints: bool,
    pub metadata_only: bool,
    pub file: Option<FileSelector>,
    /// Files of one comparison, answered with one source each.
    #[serde(deserialize_with = "file_group")]
    pub files: Option<Vec<FileSelector>>,
}

fn trimmed<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    Ok(Option::<String>::deserialize(deserializer)?.map(|value| js_trim(&value).to_owned()))
}

fn file_group<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Vec<FileSelector>>, D::Error> {
    let files = Option::<Vec<FileSelector>>::deserialize(deserializer)?;
    match &files {
        Some(files) if files.is_empty() || files.len() > REVIEW_FILE_GROUP_LIMIT => Err(
            serde::de::Error::custom("files must name between 1 and 32 files"),
        ),
        _ => Ok(files),
    }
}

/// One changed file. The field order is hashed into `diffHash`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileStat {
    pub path: String,
    pub previous_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change_type: Option<ChangeType>,
    pub additions: u64,
    pub deletions: u64,
    /// Content identity for patch cache invalidation; present only when requested.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewSource {
    pub id: String,
    pub kind: SourceKind,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit_subject: Option<String>,
    pub base_ref: Option<String>,
    pub head_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub merge_base: Option<String>,
    pub diff: String,
    pub diff_hash: String,
    pub truncated: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub patches_deferred: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub files: Option<Vec<FileStat>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum CompletionMode {
    Unchanged,
    AppendFiles,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewResult {
    pub cwd: String,
    /// ISO 8601 in UTC with milliseconds.
    pub generated_at: String,
    pub sources: Vec<ReviewSource>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub incomplete: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completion_token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completion_mode: Option<CompletionMode>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileContentsInput {
    pub cwd: String,
    pub source_kind: SourceKind,
    pub change_type: ChangeType,
    pub base_ref: Option<String>,
    pub head_ref: Option<String>,
    pub old_path: String,
    pub new_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileContents {
    pub old_contents: String,
    pub new_contents: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchCommitsInput {
    pub cwd: String,
    #[serde(default)]
    pub base_ref: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchCommit {
    pub sha: String,
    pub subject: String,
    pub committed_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BranchCommitsResult {
    pub commits: Vec<BranchCommit>,
    pub truncated: bool,
}
