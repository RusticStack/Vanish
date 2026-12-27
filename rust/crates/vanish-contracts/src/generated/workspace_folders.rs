use crate::check::{self, Rule};
use crate::de;
use crate::lit;
#[allow(unused_imports)]
use crate::*;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

string_enum! {
pub enum WorkspaceFolderState {
Git = "git",
Plain = "plain",
Missing = "missing",
}
}

string_enum! {
pub enum WorktreeLayoutCommandKind {
Create = "create",
Remove = "remove",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct TaskFolder {
    #[serde(deserialize_with = "de_string")]
    pub root: String,
    pub project_id: ProjectId,
    #[serde(deserialize_with = "de_string")]
    pub project_root: String,
    #[serde(deserialize_with = "de_string")]
    pub anchor: String,
    #[serde(deserialize_with = "de_string")]
    pub project_path: String,
    pub project_is_worktree: bool,
    pub repositories: Vec<TaskFolderRepository>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub base_branch: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct TaskFolderRepository {
    #[serde(deserialize_with = "de_string_2")]
    pub repository_path: String,
    #[serde(deserialize_with = "de_string_2")]
    pub worktree_path: String,
    #[serde(deserialize_with = "de_string")]
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct TaskFolderError {
    #[serde(rename = "_tag")]
    pub tag: lit::TaskFolderError,
    pub operation: TaskFolderErrorOperation,
    pub detail: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub cause: Option<Value>,
}

string_enum! {
pub enum TaskFolderErrorOperation {
Plan = "plan",
Create = "create",
AddRepository = "add-repository",
Remove = "remove",
Read = "read",
Approve = "approve",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceAddTaskFolderRepositoryInput {
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de_string_2")]
    pub repository_path: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceApproveLayoutCommandsInput {
    pub project_id: ProjectId,
    pub approvals: Vec<WorkspaceApproveLayoutCommandsInputApprovalsItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceApproveLayoutCommandsInputApprovalsItem {
    pub kind: WorktreeLayoutCommandKind,
    #[serde(deserialize_with = "de_option_string_2")]
    pub command: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFolder {
    #[serde(deserialize_with = "de_string")]
    pub name: String,
    #[serde(deserialize_with = "de_string_2")]
    pub path: String,
    pub state: WorkspaceFolderState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discovered: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub has_commits: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFoldersError {
    #[serde(rename = "_tag")]
    pub tag: lit::WorkspaceFoldersError,
    pub operation: WorkspaceFoldersErrorOperation,
    pub detail: String,
}

string_enum! {
pub enum WorkspaceFoldersErrorOperation {
List = "list",
Scan = "scan",
}
}

pub type WorkspaceLayoutCommandsInput = ProjectCreateFromThreadResult;

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceLayoutCommandsResult {
    pub commands: Vec<WorktreeLayoutCommand>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeLayoutCommand {
    pub kind: WorktreeLayoutCommandKind,
    pub command: String,
    pub approved: bool,
}

pub type WorkspaceListFoldersInput = ProjectCreateFromThreadResult;

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceListFoldersResult {
    pub folders: Vec<WorkspaceFolder>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceScanFoldersInput {
    #[serde(deserialize_with = "de_string")]
    pub workspace_root: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceScanFoldersResult {
    #[serde(deserialize_with = "de_string")]
    pub workspace_root: String,
    pub is_git_repository: bool,
    #[serde(deserialize_with = "de_option_string_3")]
    pub code_workspace_file: Option<String>,
    pub folders: Vec<WorkspaceScannedFolder>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceScannedFolder {
    #[serde(deserialize_with = "de_string")]
    pub path: String,
    #[serde(deserialize_with = "de_string")]
    pub name: String,
    pub is_git_repository: bool,
    pub source: WorkspaceScannedFolderSource,
}

string_enum! {
pub enum WorkspaceScannedFolderSource {
Child = "child",
CodeWorkspace = "code-workspace",
}
}

pub type WorkspaceTaskFolderInput = OrchestrationV2GetWorktreeThreadIdsInput;

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceTaskFolderResult {
    #[serde(deserialize_with = "de::required")]
    pub task_folder: Option<TaskFolder>,
}

/// What goes for good when a worktree is deleted. Empty: nothing.
#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceWorktreeLossesResult {
    pub losses: Vec<WorktreeLoss>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeLoss {
    /// The repository or the folder it is about.
    pub name: String,
    /// What is lost there, or why nobody can say, in words that follow the name.
    pub reason: String,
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

fn check_string_2(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::NonBlank])?;
    Ok(())
}

fn de_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_2(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Max(4096)])?;
    }
    Ok(())
}

fn de_option_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::required(d)?;
    check_option_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_3(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank])?;
    }
    Ok(())
}

fn de_option_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::required(d)?;
    check_option_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}
