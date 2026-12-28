//! Source control choices are local to the checkout's computer. A display
//! address never includes credentials. A confirmation lasts for one request.
use serde::Serialize;

use crate::Read;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct GitHomeInput {
    pub cwd: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct GitSetHomesInput {
    pub cwd: String,
    pub primary: Option<String>,
    pub mirror: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct GitRescueMirrorInput {
    pub cwd: String,
    pub mirror: String,
    pub branch: String,
    pub oid: String,
    pub local: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct GitDownloadLargeFilesInput {
    pub cwd: String,
    pub confirmation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct GitHome {
    pub name: String,
    pub host: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct GitLfsEndpoint {
    pub address: String,
    pub confirmation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct GitLargeFiles {
    pub installed: bool,
    pub missing_files: u64,
    pub missing_bytes: u64,
    pub download: Option<GitLfsEndpoint>,
    pub upload: Option<GitLfsEndpoint>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct GitHomes {
    pub remotes: Vec<GitHome>,
    /// Effective primary, including the default when no choice is stored.
    pub primary: Option<String>,
    /// The stored choice, also if the remote was deleted.
    pub chosen_primary: Option<String>,
    pub mirror: Option<String>,
    /// Where Git would otherwise push the current branch.
    pub git_push_remote: Option<String>,
    pub large_files: Option<GitLargeFiles>,
    pub large_files_error: Option<String>,
}

string_enum! {
    pub enum GitMirrorState {
        InSync = "in-sync",
        Behind = "behind",
        Own = "own",
        Unknown = "unknown",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct GitMirrorBranch {
    pub name: String,
    pub state: GitMirrorState,
    pub primary_oid: Option<String>,
    pub mirror_oid: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct GitMirrorComparison {
    pub primary: String,
    pub mirror: String,
    pub state: GitMirrorState,
    pub branches: Vec<GitMirrorBranch>,
    pub reason: Option<String>,
    pub last_error: Option<String>,
    /// The brief period after a push in which lag is expected.
    pub grace_ms: u64,
}
