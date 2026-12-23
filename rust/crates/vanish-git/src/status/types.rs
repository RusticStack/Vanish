//! What the status code answers, spelled on the wire as the TypeScript contracts spell it.

use std::sync::Arc;

use serde::{Deserialize, Serialize, Serializer};

fn shared<S: Serializer>(local: &Arc<LocalStatus>, serializer: S) -> Result<S::Ok, S::Error> {
    local.as_ref().serialize(serializer)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileChange {
    pub path: String,
    pub insertions: u64,
    pub deletions: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkingTree {
    /// The worktree root every path is relative to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root_path: Option<String>,
    pub files: Vec<FileChange>,
    /// Set, with the two fields below, for a subscriber that does not take the file list.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub files_omitted: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub files_digest: Option<String>,
    pub insertions: u64,
    pub deletions: u64,
}

/// Everything the branch changes against its base, uncommitted and untracked files included.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchChanges {
    pub base_ref: Option<String>,
    pub insertions: u64,
    pub deletions: u64,
}

/// The local status of a directory (`GitStatusDetails`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalDetails {
    pub is_repo: bool,
    pub has_origin_remote: bool,
    pub is_default_branch: bool,
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head_sha: Option<String>,
    pub upstream_ref: Option<String>,
    pub has_working_tree_changes: bool,
    pub working_tree: WorkingTree,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch_changes: Option<BranchChanges>,
    pub has_upstream: bool,
    pub ahead_count: u64,
    pub behind_count: u64,
    pub ahead_of_default_count: u64,
}

/// How a branch stands against its upstream and the default branch (`GitRemoteStatusDetails`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteDetails {
    pub is_repo: bool,
    pub has_primary_remote: bool,
    pub default_branch: Option<String>,
    pub is_default_branch: bool,
    pub branch: Option<String>,
    pub upstream_ref: Option<String>,
    pub has_upstream: bool,
    pub ahead_count: u64,
    pub behind_count: u64,
    pub ahead_of_default_count: u64,
}

#[derive(Debug, Clone, Default)]
pub struct LocalOptions {
    pub without_divergence: bool,
    pub without_numstat: bool,
    /// Also total the branch against its base.
    pub include_branch_changes: bool,
    /// On a Windows drive under WSL, check every stat field rather than wait for a refresh.
    pub full_stat_check: bool,
}

#[derive(Debug, Clone, Default)]
pub struct RemoteOptions {
    /// Leave the remote-tracking refs as they were last fetched.
    pub without_refresh: bool,
    pub without_ahead_of_default: bool,
    /// Fail when a branch with an upstream cannot be compared with it, and fetch first.
    pub require_divergence: bool,
    /// Wait for the upstream fetch to end, not only for its five seconds.
    pub await_fetch: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceControlProviderInfo {
    pub kind: String,
    pub name: String,
    #[serde(rename = "baseUrl")]
    pub base_url: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChangeRequestState {
    Open,
    Closed,
    Merged,
}

/// The pull request of the checked-out branch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeRequest {
    pub number: u64,
    pub title: String,
    pub url: String,
    pub base_ref: String,
    pub head_ref: String,
    pub state: ChangeRequestState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_draft: Option<bool>,
    /// Absent, `null` or a time, as the provider answered.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<Option<String>>,
}

/// `VcsStatusLocalResult`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalStatus {
    pub is_repo: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_control_provider: Option<SourceControlProviderInfo>,
    pub has_primary_remote: bool,
    pub is_default_ref: bool,
    pub ref_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head_sha: Option<String>,
    pub has_working_tree_changes: bool,
    pub working_tree: WorkingTree,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch_changes: Option<BranchChanges>,
}

/// `VcsStatusRemoteResult`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteStatus {
    pub has_upstream: bool,
    pub ahead_count: u64,
    pub behind_count: u64,
    pub ahead_of_default_count: u64,
    pub pr: Option<ChangeRequest>,
    /// Changes when the server sees the repository's refs move.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refs_revision: Option<u64>,
}

/// `VcsStatusResult`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FullStatus {
    #[serde(flatten)]
    pub local: LocalStatus,
    #[serde(flatten)]
    pub remote: RemoteStatus,
}

impl FullStatus {
    /// A repository nobody has a remote answer for reads as level with everything.
    #[must_use]
    pub fn merge(local: LocalStatus, remote: Option<RemoteStatus>) -> Self {
        Self {
            local,
            remote: remote.unwrap_or_default(),
        }
    }
}

/// `VcsRefreshStatusResult`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RefreshedStatus {
    #[serde(flatten)]
    pub status: FullStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refs_digest: Option<String>,
}

/// `VcsStatusStreamEvent`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "_tag")]
pub enum StatusEvent {
    #[serde(rename = "snapshot")]
    Snapshot {
        #[serde(serialize_with = "shared")]
        local: Arc<LocalStatus>,
        remote: Option<RemoteStatus>,
    },
    #[serde(rename = "localUpdated")]
    LocalUpdated {
        #[serde(serialize_with = "shared")]
        local: Arc<LocalStatus>,
    },
    #[serde(rename = "remoteUpdated")]
    RemoteUpdated { remote: Option<RemoteStatus> },
}

/// `VcsBranchStatus`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchStatus {
    pub ref_name: Option<String>,
    pub is_repo: bool,
}

/// `VcsStatusSubscriptionInput`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionInput {
    pub cwd: String,
    /// Passive observers receive cached remote status without keeping its refresh loop.
    #[serde(default)]
    pub include_remote: Option<bool>,
    #[serde(default)]
    pub omit_working_tree_files: Option<bool>,
}
