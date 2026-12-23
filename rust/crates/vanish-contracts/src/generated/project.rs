//! Types of `packages/contracts/src/project.ts`.

use crate::check::{self, Rule};
use crate::de;
use crate::lit;
#[allow(unused_imports)]
use crate::*;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

string_enum! {
pub enum ProjectEntriesFailure {
WorkspaceRootNotFound = "workspace_root_not_found",
WorkspaceRootCreateFailed = "workspace_root_create_failed",
WorkspaceRootStatFailed = "workspace_root_stat_failed",
WorkspaceRootNotDirectory = "workspace_root_not_directory",
SearchIndexCreateFailed = "search_index_create_failed",
SearchIndexScanTimedOut = "search_index_scan_timed_out",
SearchIndexSearchFailed = "search_index_search_failed",
DirectoryListFailed = "directory_list_failed",
}
}

string_enum! {
pub enum ProjectEntryKind {
File = "file",
Directory = "directory",
}
}

string_enum! {
pub enum ProjectFileFailure {
WorkspacePathOutsideRoot = "workspace_path_outside_root",
ResolvedPathOutsideRoot = "resolved_path_outside_root",
PathNotFile = "path_not_file",
BinaryFile = "binary_file",
ChangedOnDisk = "changed_on_disk",
OperationFailed = "operation_failed",
}
}

string_enum! {
pub enum ProjectFileOperation {
RealpathWorkspaceRoot = "realpath-workspace-root",
RealpathTarget = "realpath-target",
Open = "open",
Stat = "stat",
Read = "read",
Close = "close",
MakeDirectory = "make-directory",
WriteFile = "write-file",
}
}

string_enum! {
pub enum ProjectIconColor {
Gray = "gray",
Red = "red",
Orange = "orange",
Amber = "amber",
Yellow = "yellow",
Lime = "lime",
Green = "green",
Emerald = "emerald",
Teal = "teal",
Cyan = "cyan",
Sky = "sky",
Blue = "blue",
Indigo = "indigo",
Violet = "violet",
Purple = "purple",
Fuchsia = "fuchsia",
Pink = "pink",
Rose = "rose",
}
}

string_enum! {
pub enum ProjectScriptIcon {
Play = "play",
Test = "test",
Lint = "lint",
Configure = "configure",
Build = "build",
Debug = "debug",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectScript {
    #[serde(deserialize_with = "de_string")]
    pub id: String,
    #[serde(deserialize_with = "de_string")]
    pub name: String,
    #[serde(deserialize_with = "de_string")]
    pub command: String,
    pub icon: ProjectScriptIcon,
    pub run_on_worktree_create: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_on_settle: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_on_settle: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r#async: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub preview_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_open_preview: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectTrackedFolder {
    #[serde(deserialize_with = "de_string_2")]
    pub path: String,
    #[serde(deserialize_with = "de_string_3")]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discovered: Option<bool>,
}

tagged_union! {
pub enum ProjectIconOverride: "kind" {
Lucide(ProjectIconOverrideLucide) = Some("lucide"),
Emoji(ProjectIconOverrideEmoji) = Some("emoji"),
Monogram(ProjectIconOverrideMonogram) = Some("monogram"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectIconOverrideLucide {
    pub kind: lit::Lucide,
    #[serde(deserialize_with = "de_string_4")]
    pub name: String,
    pub color: ProjectIconColor,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectIconOverrideEmoji {
    pub kind: lit::Emoji,
    #[serde(deserialize_with = "de_string_5")]
    pub emoji: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectIconOverrideMonogram {
    pub kind: lit::Monogram,
    #[serde(deserialize_with = "de_string_6")]
    pub text: String,
    pub color: ProjectIconColor,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: ProjectId,
    #[serde(deserialize_with = "de_string")]
    pub title: String,
    #[serde(deserialize_with = "de_string")]
    pub workspace_root: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub repository_identity: Option<Option<RepositoryIdentity>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_string"
    )]
    pub favicon_path: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub project_icon: Option<Option<ReceivedProjectIcon>>,
    #[serde(deserialize_with = "de::required")]
    pub default_model_selection: Option<ModelSelection>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub default_thread_env_mode: Option<Option<ThreadEnvMode>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_pull: Option<bool>,
    pub scripts: Vec<ProjectScript>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_project_tracked_folder"
    )]
    pub tracked_folders: Option<Vec<ProjectTrackedFolder>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub pinned_at: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub archived_at: Option<Option<String>>,
    pub created_at: String,
    pub updated_at: String,
    #[serde(deserialize_with = "de::required")]
    pub deleted_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectAddedFoldersItem {
    #[serde(deserialize_with = "de_string_2")]
    pub path: String,
    #[serde(deserialize_with = "de_string_3")]
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectContentMatch {
    #[serde(deserialize_with = "de_string_7")]
    pub path: String,
    #[serde(deserialize_with = "de_u64")]
    pub line_number: u64,
    pub line_content: String,
    pub match_ranges: Vec<ProjectContentMatchRange>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectContentMatchRange {
    #[serde(deserialize_with = "de_u64_2")]
    pub start: u64,
    #[serde(deserialize_with = "de_u64_2")]
    pub end: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectCreateFromThreadInput {
    pub thread_id: ThreadId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectCreateFromThreadResult {
    pub project_id: ProjectId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectCreateNewInput {
    #[serde(deserialize_with = "de_string_8")]
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectCreateNewResult {
    pub project_id: ProjectId,
    #[serde(deserialize_with = "de_string")]
    pub workspace_root: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub commit_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectCreatePayload {
    #[serde(deserialize_with = "de_string")]
    pub title: String,
    #[serde(deserialize_with = "de_string")]
    pub workspace_root: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub create_workspace_root_if_missing: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub default_model_selection: Option<Option<ModelSelection>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scripts: Option<Vec<ProjectScript>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_project_added_folders_item"
    )]
    pub tracked_folders: Option<Vec<ProjectAddedFoldersItem>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectEnsureScratchResult {
    pub project_id: ProjectId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectEntry {
    #[serde(deserialize_with = "de_string_7")]
    pub path: String,
    pub kind: ProjectEntryKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ignored: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectIgnoredFile {
    #[serde(deserialize_with = "de_string_7")]
    pub path: String,
    #[serde(deserialize_with = "de_u64_2")]
    pub byte_length: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectListEntriesError {
    #[serde(rename = "_tag")]
    pub tag: lit::ProjectListEntriesError,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2_2"
    )]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<ProjectEntriesFailure>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2_2"
    )]
    pub normalized_cwd: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub timeout: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub detail: Option<String>,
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
pub struct ProjectListEntriesInput {
    #[serde(deserialize_with = "de_string_2")]
    pub cwd: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directory_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectListEntriesResult {
    pub entries: Vec<ProjectEntry>,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectListIgnoredFilesInput {
    #[serde(deserialize_with = "de_string")]
    pub cwd: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_3"
    )]
    pub query: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectListIgnoredFilesResult {
    pub files: Vec<ProjectIgnoredFile>,
    pub truncated: bool,
}

tagged_union! {
pub enum ProjectMutation: "type" {
ProjectCreate(Box<ProjectMutationProjectCreate>) = Some("project.create"),
ProjectUpdate(Box<ProjectMutationProjectUpdate>) = Some("project.update"),
ProjectDelete(ProjectMutationProjectDelete) = Some("project.delete"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectMutationProjectCreate {
    pub r#type: lit::ProjectCreate,
    pub command_id: CommandId,
    pub project_id: ProjectId,
    #[serde(deserialize_with = "de_string")]
    pub title: String,
    #[serde(deserialize_with = "de_string")]
    pub workspace_root: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub create_workspace_root_if_missing: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub default_model_selection: Option<Option<ModelSelection>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scripts: Option<Vec<ProjectScript>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_project_added_folders_item"
    )]
    pub tracked_folders: Option<Vec<ProjectAddedFoldersItem>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectMutationProjectUpdate {
    pub r#type: lit::ProjectUpdate,
    pub command_id: CommandId,
    pub project_id: ProjectId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub title: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub workspace_root: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub default_model_selection: Option<Option<ModelSelection>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_pull: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub project_icon: Option<Option<ProjectIconOverride>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_string"
    )]
    pub favicon_path: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub default_thread_env_mode: Option<Option<ThreadEnvMode>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scripts: Option<Vec<ProjectScript>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_project_added_folders_item"
    )]
    pub tracked_folders: Option<Vec<ProjectAddedFoldersItem>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_project_added_folders_item"
    )]
    pub track_folders: Option<Vec<ProjectAddedFoldersItem>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_string"
    )]
    pub untrack_folders: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectMutationProjectDelete {
    pub r#type: lit::ProjectDelete,
    pub command_id: CommandId,
    pub project_id: ProjectId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub force: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_thread_ids: Option<Vec<ThreadId>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub snapshot_sequence: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectMutationError {
    #[serde(rename = "_tag")]
    pub tag: lit::ProjectMutationError,
    pub command_id: CommandId,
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
pub struct ProjectReadFileError {
    #[serde(rename = "_tag")]
    pub tag: lit::ProjectReadFileError,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub cwd: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_4"
    )]
    pub relative_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<ProjectFileFailure>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_4"
    )]
    pub resolved_path: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub resolved_workspace_root: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<ProjectFileOperation>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_4"
    )]
    pub operation_path: Option<String>,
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
pub struct ProjectReadFileInput {
    #[serde(deserialize_with = "de_string")]
    pub cwd: String,
    #[serde(deserialize_with = "de_string_9")]
    pub relative_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_missing: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectReadFileResult {
    #[serde(deserialize_with = "de_string_7")]
    pub relative_path: String,
    pub contents: String,
    #[serde(deserialize_with = "de_u64_2")]
    pub byte_length: u64,
    pub truncated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exists: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_only: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSearchContentsError {
    #[serde(rename = "_tag")]
    pub tag: lit::ProjectSearchContentsError,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub cwd: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub query_length: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub limit: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<ProjectEntriesFailure>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub normalized_cwd: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub timeout: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub detail: Option<String>,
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
pub struct ProjectSearchContentsInput {
    #[serde(deserialize_with = "de_string")]
    pub cwd: String,
    #[serde(deserialize_with = "de_string_10")]
    pub query: String,
    #[serde(deserialize_with = "de_u64_3")]
    pub limit: u64,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub use_regex: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSearchContentsResult {
    pub matches: Vec<ProjectContentMatch>,
    pub truncated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub regex_fallback_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSearchEntriesError {
    #[serde(rename = "_tag")]
    pub tag: lit::ProjectSearchEntriesError,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub cwd: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub query_length: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub limit: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<ProjectEntriesFailure>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub normalized_cwd: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub timeout: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub detail: Option<String>,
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
pub struct ProjectSearchEntriesInput {
    #[serde(deserialize_with = "de_string")]
    pub cwd: String,
    #[serde(deserialize_with = "de_string_11")]
    pub query: String,
    #[serde(deserialize_with = "de_u64_4")]
    pub limit: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<ProjectEntryKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_only: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSearchEntriesResult {
    pub entries: Vec<ProjectEntry>,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSnapshot {
    pub projects: Vec<Project>,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectUpdatePayload {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub title: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub workspace_root: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub default_model_selection: Option<Option<ModelSelection>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_pull: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub project_icon: Option<Option<ProjectIconOverride>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_string"
    )]
    pub favicon_path: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub default_thread_env_mode: Option<Option<ThreadEnvMode>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scripts: Option<Vec<ProjectScript>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_project_added_folders_item"
    )]
    pub tracked_folders: Option<Vec<ProjectAddedFoldersItem>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectWriteFileError {
    #[serde(rename = "_tag")]
    pub tag: lit::ProjectWriteFileError,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub cwd: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_4"
    )]
    pub relative_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<ProjectFileFailure>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_4"
    )]
    pub resolved_path: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub resolved_workspace_root: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<ProjectFileOperation>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_4"
    )]
    pub operation_path: Option<String>,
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
pub struct ProjectWriteFileInput {
    #[serde(deserialize_with = "de_string")]
    pub cwd: String,
    #[serde(deserialize_with = "de_string_9")]
    pub relative_path: String,
    pub contents: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub if_revisions: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectWriteFileResult {
    #[serde(deserialize_with = "de_string_7")]
    pub relative_path: String,
}

pub type ProjectAddedFolders = Vec<ProjectAddedFoldersItem>;

pub type ProjectFaviconPath = String;

pub type ProjectMonogramText = String;

pub type ProjectTrackedFolders = Vec<ProjectTrackedFolder>;

pub type StoredProjectIcon = ProjectIconOverride;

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
        check::text(x0, &[Rule::Trim, Rule::NonBlank])?;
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

fn check_string_3(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(128)])?;
    Ok(())
}

fn de_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_4(v: &mut String) -> check::Checked {
    check::text(
        v,
        &[
            Rule::Trim,
            Rule::NonBlank,
            Rule::Max(64),
            Rule::Pattern("^[a-z0-9]+(?:-[a-z0-9]+)*$"),
        ],
    )?;
    Ok(())
}

fn de_string_4<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_5(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(32)])?;
    Ok(())
}

fn de_string_5<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_5(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_6(v: &mut String) -> check::Checked {
    check::text(
        v,
        &[
            Rule::Trim,
            Rule::NonBlank,
            Rule::Max(32),
            Rule::Pattern("^[\\p{L}\\p{N}][\\p{L}\\p{N}\\p{M}\\x{200c}\\x{200d}]*$"),
        ],
    )?;
    Ok(())
}

fn de_string_6<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_6(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_option_string(v: &mut Option<Option<String>>) -> check::Checked {
    if let Some(x0) = v.as_mut()
        && let Some(x1) = x0.as_mut()
    {
        check::text(x1, &[Rule::NonBlank])?;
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

fn check_option_vec_project_tracked_folder(
    v: &mut Option<Vec<ProjectTrackedFolder>>,
) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::max_items(x0.len(), 128)?;
    }
    Ok(())
}

fn de_option_vec_project_tracked_folder<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<ProjectTrackedFolder>>, D::Error> {
    let mut value = <Option<Vec<ProjectTrackedFolder>>>::deserialize(d)?;
    check_option_vec_project_tracked_folder(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_7(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Min(1)])?;
    Ok(())
}

fn de_string_7<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_7(&mut value).map_err(D::Error::custom)?;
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

fn check_u64_2(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(0.0)])?;
    Ok(())
}

fn de_u64_2<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_8(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(200)])?;
    Ok(())
}

fn de_string_8<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_8(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_option_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::some(d)?;
    check_option_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_vec_project_added_folders_item(
    v: &mut Option<Vec<ProjectAddedFoldersItem>>,
) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::max_items(x0.len(), 128)?;
    }
    Ok(())
}

fn de_option_vec_project_added_folders_item<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<ProjectAddedFoldersItem>>, D::Error> {
    let mut value = <Option<Vec<ProjectAddedFoldersItem>>>::deserialize(d)?;
    check_option_vec_project_added_folders_item(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_2(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::NonBlank])?;
    }
    Ok(())
}

fn de_option_string_2_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_3(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::Max(256)])?;
    }
    Ok(())
}

fn de_option_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::some(d)?;
    check_option_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_vec_string(v: &mut Option<Vec<String>>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        for x1 in x0.iter_mut() {
            check::text(x1, &[Rule::NonBlank])?;
        }
    }
    Ok(())
}

fn de_option_vec_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<String>>, D::Error> {
    let mut value = <Option<Vec<String>>>::deserialize(d)?;
    check_option_vec_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_u64(v: &mut Option<u64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::SafeInt, Rule::Ge(0.0)])?;
    }
    Ok(())
}

fn de_option_u64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = <Option<u64>>::deserialize(d)?;
    check_option_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_4(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Min(1)])?;
    }
    Ok(())
}

fn de_option_string_4<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_9(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Min(1), Rule::Max(4096)])?;
    Ok(())
}

fn de_string_9<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_9(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_u64_2(v: &mut Option<u64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::SafeInt, Rule::Ge(1.0)])?;
    }
    Ok(())
}

fn de_option_u64_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = <Option<u64>>::deserialize(d)?;
    check_option_u64_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_10(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Min(1), Rule::Max(256)])?;
    Ok(())
}

fn de_string_10<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_10(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_u64_3(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(1.0), Rule::Le(500.0)])?;
    Ok(())
}

fn de_u64_3<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_11(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::Max(256)])?;
    Ok(())
}

fn de_string_11<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_11(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_u64_4(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(1.0), Rule::Le(200.0)])?;
    Ok(())
}

fn de_u64_4<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}
