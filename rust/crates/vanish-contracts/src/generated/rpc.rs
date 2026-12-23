//! Types of `packages/contracts/src/rpc.ts`.

use serde::{Serialize, Deserialize, Deserializer};
use serde::de::Error as _;
#[allow(unused_imports)]
use crate::*;
use crate::check::{self, Rule};
use crate::de;
use crate::lit;

tagged_union! {
pub enum ThreadWorkspaceDestination: "type" {
Project(ThreadWorkspaceDestinationProject) = Some("project"),
Scratch(ThreadWorkspaceDestinationScratch) = Some("scratch"),
Directory(ThreadWorkspaceDestinationDirectory) = Some("directory"),
ProjectDirectory(ThreadWorkspaceDestinationProjectDirectory) = Some("project-directory"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadWorkspaceDestinationProject {
pub r#type: lit::Project,
pub project_id: ProjectId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadWorkspaceDestinationScratch {
pub r#type: lit::Scratch,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadWorkspaceDestinationDirectory {
pub r#type: lit::Directory,
#[serde(deserialize_with = "de_string")]
pub path: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadWorkspaceDestinationProjectDirectory {
pub r#type: lit::ProjectDirectory,
#[serde(deserialize_with = "de_string")]
pub path: String,
}

tagged_union! {
pub enum IssuesListError: "_tag" {
IssueUnavailableError(IssueUnavailableError) = Some("IssueUnavailableError"),
IssueOperationError(IssueOperationError) = Some("IssueOperationError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerProbeOutput {
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub server_time: Option<String>,
}

tagged_union! {
pub enum ServerGetConfigError: "_tag" {
KeybindingsConfigParseError(KeybindingsConfigError) = Some("KeybindingsConfigParseError"),
ServerSettingsError(Box<ServerSettingsError>) = Some("ServerSettingsError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerRefreshProvidersInput {
#[serde(default, skip_serializing_if = "Option::is_none")]
pub instance_id: Option<ProviderInstanceId>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de_option_string")]
pub cwd: Option<String>,
#[serde(default, skip_serializing_if = "Option::is_none")]
pub fresh: Option<bool>,
#[serde(default, skip_serializing_if = "Option::is_none")]
pub refresh_models: Option<bool>,
#[serde(default, skip_serializing_if = "Option::is_none")]
pub model_catalog_only: Option<bool>,
#[serde(default, skip_serializing_if = "Option::is_none")]
pub limits_only: Option<bool>,
#[serde(default, skip_serializing_if = "Option::is_none")]
pub reload_secrets: Option<bool>,
#[serde(default, skip_serializing_if = "Option::is_none")]
pub workspace_snapshots_on_demand: Option<bool>,
#[serde(default, skip_serializing_if = "Option::is_none")]
pub usage_limits_command: Option<bool>,
#[serde(default, skip_serializing_if = "Option::is_none")]
pub provider_catalogs_on_demand: Option<bool>,
#[serde(default, skip_serializing_if = "Option::is_none")]
pub omit_providers: Option<bool>,
#[serde(default, skip_serializing_if = "Option::is_none")]
pub machine_catalog: Option<bool>,
}

tagged_union! {
pub enum ServerRefreshProvidersError: "_tag" {
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
ProviderSetupError(ProviderSetupError) = Some("ProviderSetupError"),
}
}

tagged_union! {
pub enum ToolsListError: "_tag" {
AgentToolsListError(AgentToolsListError) = Some("AgentToolsListError"),
ServerSettingsError(Box<ServerSettingsError>) = Some("ServerSettingsError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum ServerUpdateProviderError: "_tag" {
ServerProviderUpdateError(ServerProviderUpdateError) = Some("ServerProviderUpdateError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum ServerUpdateServerError: "_tag" {
ServerSelfUpdateError(ServerSelfUpdateError) = Some("ServerSelfUpdateError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum ServerGetNpmReleaseError: "_tag" {
ServerNpmReleaseError(ServerNpmReleaseError) = Some("ServerNpmReleaseError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum ServerUpsertKeybindingError: "_tag" {
KeybindingsConfigParseError(KeybindingsConfigError) = Some("KeybindingsConfigParseError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum ServerRunStorageCleanupError: "_tag" {
ServerSettingsError(Box<ServerSettingsError>) = Some("ServerSettingsError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum ServerReclaimDatabaseSpaceError: "_tag" {
DatabaseReclaimError(DatabaseReclaimError) = Some("DatabaseReclaimError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerUpdateSettingsInput {
pub patch: ClientServerSettingsPatch,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub provider_instance_mutation: Option<ProviderInstanceMutation>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub sparse_result: Option<bool>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de_option_string_2")]
pub settings_defaults_digest: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerLinksListOutput {
pub links: Vec<PeerLinkSummary>,
}

tagged_union! {
pub enum PeerLinksListError: "_tag" {
PeerLinkError(PeerLinkError) = Some("PeerLinkError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerLinksNamesOutput {
pub links: Vec<PeerLinkName>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadHandoffOptionsInput {
pub thread_id: ThreadId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadHandoffOptionsOutput {
pub options: Vec<ThreadHandoffOptionsOutputOptionsItem>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub scratch: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadHandoffOptionsOutputOptionsItem {
pub environment_id: EnvironmentId,
pub label: String,
#[serde(deserialize_with = "de::required")]
pub project_id: Option<ProjectId>,
#[serde(deserialize_with = "de::required")]
pub reason: Option<String>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub project_selection_required: Option<bool>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub project_choices: Option<Vec<ThreadHandoffOptionsOutputOptionsItemProjectChoicesItem>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadHandoffOptionsOutputOptionsItemProjectChoicesItem {
pub id: ProjectId,
#[serde(deserialize_with = "de_string")]
pub title: String,
#[serde(deserialize_with = "de_string")]
pub workspace_root: String,
}

tagged_union! {
pub enum ThreadHandoffOptionsError: "_tag" {
ThreadHandoffError(ThreadHandoffError) = Some("ThreadHandoffError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadHandoffStartInput {
pub thread_id: ThreadId,
pub environment_id: EnvironmentId,
#[serde(default, skip_serializing_if = "Option::is_none")]
pub project_id: Option<ProjectId>,
#[serde(default, skip_serializing_if = "Option::is_none")]
pub turn_item_id: Option<TurnItemId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadHandoffCancelInput {
pub thread_id: ThreadId,
#[serde(default, skip_serializing_if = "Option::is_none")]
pub turn_item_id: Option<TurnItemId>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de_option_string")]
pub handoff_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadHandoffAdoptInput {
pub thread_id: ThreadId,
}

tagged_union! {
pub enum PeerLinksAnswerRequestError: "_tag" {
PeerLinkRequestError(PeerLinkRequestError) = Some("PeerLinkRequestError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum PeerLinksSubscribeThreadError: "_tag" {
PeerLinkThreadReadError(PeerLinkThreadReadError) = Some("PeerLinkThreadReadError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerCheckSecretSourceInput {
pub source: SecretReference,
}

tagged_union! {
pub enum ServerListTextGeneratorModelsError: "_tag" {
TextGeneratorError(TextGeneratorError) = Some("TextGeneratorError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum ServerPrepareTriageError2: "_tag" {
ServerPrepareTriageError(ServerPrepareTriageError) = Some("ServerPrepareTriageError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum ServerGetUsageSummaryError: "_tag" {
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
UsageReadError(UsageReadError) = Some("UsageReadError"),
}
}

tagged_union! {
pub enum WorkflowsGetError: "_tag" {
WorkflowRequestError(WorkflowRequestError) = Some("WorkflowRequestError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum ScheduledTasksSubscribeError: "_tag" {
ScheduledTaskError(ScheduledTaskError) = Some("ScheduledTaskError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum SecretsAnswerRequestError: "_tag" {
SecretRequestError(SecretRequestError) = Some("SecretRequestError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum PullRequestsListError: "_tag" {
PullRequestUnavailableError(Box<PullRequestUnavailableError>) = Some("PullRequestUnavailableError"),
PullRequestOperationError(Box<PullRequestOperationError>) = Some("PullRequestOperationError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum SourceControlLookupRepositoryError: "_tag" {
SourceControlRepositoryError(SourceControlRepositoryError) = Some("SourceControlRepositoryError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum SourceControlSignInStartError: "_tag" {
SourceControlSignInError(SourceControlSignInError) = Some("SourceControlSignInError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum ProjectCloneStartError: "_tag" {
SourceControlRepositoryError(SourceControlRepositoryError) = Some("SourceControlRepositoryError"),
OrchestrationDispatchCommandError(OrchestrationDispatchCommandError) = Some("OrchestrationDispatchCommandError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum ProjectsListEntriesError: "_tag" {
ProjectListEntriesError(ProjectListEntriesError) = Some("ProjectListEntriesError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum ProjectsReadFileError: "_tag" {
ProjectReadFileError(Box<ProjectReadFileError>) = Some("ProjectReadFileError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum ProjectsSearchContentsError: "_tag" {
ProjectSearchContentsError(Box<ProjectSearchContentsError>) = Some("ProjectSearchContentsError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum ProjectsSearchEntriesError: "_tag" {
ProjectSearchEntriesError(Box<ProjectSearchEntriesError>) = Some("ProjectSearchEntriesError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum ProjectsEnsureScratchError: "_tag" {
OrchestrationDispatchCommandError(OrchestrationDispatchCommandError) = Some("OrchestrationDispatchCommandError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadsMoveWorkspaceInput {
pub thread_id: ThreadId,
pub target: ThreadWorkspaceDestination,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadsMoveWorkspaceOutput {
pub project_id: ProjectId,
#[serde(deserialize_with = "de_string")]
pub cwd: String,
}

tagged_union! {
pub enum ProjectsWriteFileError: "_tag" {
ProjectWriteFileError(Box<ProjectWriteFileError>) = Some("ProjectWriteFileError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum ProjectsMutateError: "_tag" {
ProjectMutationError(ProjectMutationError) = Some("ProjectMutationError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum ShellOpenInEditorError: "_tag" {
ExternalLauncherUnknownEditorError(ExternalLauncherUnknownEditorError) = Some("ExternalLauncherUnknownEditorError"),
ExternalLauncherUnsupportedEditorError(ExternalLauncherUnsupportedEditorError) = Some("ExternalLauncherUnsupportedEditorError"),
ExternalLauncherCommandNotFoundError(ExternalLauncherCommandNotFoundError) = Some("ExternalLauncherCommandNotFoundError"),
ExternalLauncherUnsupportedTargetError(ExternalLauncherUnsupportedTargetError) = Some("ExternalLauncherUnsupportedTargetError"),
ExternalLauncherRevealTargetMissingError(ExternalLauncherRevealTargetMissingError) = Some("ExternalLauncherRevealTargetMissingError"),
ExternalLauncherNoDesktopSessionError(ExternalLauncherNoDesktopSessionError) = Some("ExternalLauncherNoDesktopSessionError"),
ExternalLauncherBrowserSpawnError(ExternalLauncherBrowserSpawnError) = Some("ExternalLauncherBrowserSpawnError"),
ExternalLauncherEditorSpawnError(ExternalLauncherEditorSpawnError) = Some("ExternalLauncherEditorSpawnError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum FilesystemBrowseError2: "_tag" {
FilesystemBrowseError(FilesystemBrowseError) = Some("FilesystemBrowseError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum WorkspaceListFoldersError: "_tag" {
WorkspaceFoldersError(WorkspaceFoldersError) = Some("WorkspaceFoldersError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum WorkspaceTaskFolderError: "_tag" {
TaskFolderError(TaskFolderError) = Some("TaskFolderError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum AgentSessionsScanError: "_tag" {
AgentSessionScanError(AgentSessionScanError) = Some("AgentSessionScanError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum AgentSessionsImportError: "_tag" {
AgentSessionImportProjectChangedError(AgentSessionImportProjectChangedError) = Some("AgentSessionImportProjectChangedError"),
AgentSessionImportProjectNotFoundError(AgentSessionImportProjectNotFoundError) = Some("AgentSessionImportProjectNotFoundError"),
AgentSessionScanError(AgentSessionScanError) = Some("AgentSessionScanError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum AssetsCreateUrlError: "_tag" {
AssetWorkspaceContextNotFoundError(AssetWorkspaceContextNotFoundError) = Some("AssetWorkspaceContextNotFoundError"),
AssetWorkspaceContextResolutionError(AssetWorkspaceContextResolutionError) = Some("AssetWorkspaceContextResolutionError"),
AssetWorkspaceRootNormalizationError(AssetWorkspaceRootNormalizationError) = Some("AssetWorkspaceRootNormalizationError"),
AssetWorkspacePathValidationError(AssetWorkspacePathValidationError) = Some("AssetWorkspacePathValidationError"),
AssetPreviewTypeValidationError(AssetPreviewTypeValidationError) = Some("AssetPreviewTypeValidationError"),
AssetWorkspaceAssetInspectionError(AssetWorkspaceAssetInspectionError) = Some("AssetWorkspaceAssetInspectionError"),
AssetWorkspaceAssetNotFoundError(AssetWorkspaceAssetNotFoundError) = Some("AssetWorkspaceAssetNotFoundError"),
AssetWorkspaceResolutionError(AssetWorkspaceResolutionError) = Some("AssetWorkspaceResolutionError"),
AssetAttachmentNotFoundError(AssetAttachmentNotFoundError) = Some("AssetAttachmentNotFoundError"),
AssetProjectFaviconResolutionError(AssetProjectFaviconResolutionError) = Some("AssetProjectFaviconResolutionError"),
AssetProjectFaviconInspectionError(AssetProjectFaviconInspectionError) = Some("AssetProjectFaviconInspectionError"),
AssetProjectFaviconNotFoundError(AssetProjectFaviconNotFoundError) = Some("AssetProjectFaviconNotFoundError"),
AssetGitHubMediaUrlValidationError(AssetSourceControlMediaUrlValidationError) = Some("AssetGitHubMediaUrlValidationError"),
AssetSigningKeyLoadError(AssetSigningKeyLoadError) = Some("AssetSigningKeyLoadError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum AssetsPersistChatAttachmentsError: "_tag" {
PersistChatAttachmentsError(PersistChatAttachmentsError) = Some("PersistChatAttachmentsError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum AttachmentsCreateUploadUrlError: "_tag" {
AttachmentUploadSigningKeyError(AttachmentUploadSigningKeyError) = Some("AttachmentUploadSigningKeyError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum McpAppsCallToolError: "_tag" {
McpAppRequestError(McpAppRequestError) = Some("McpAppRequestError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum ProviderUploadFeedbackError2: "_tag" {
ProviderUploadFeedbackError(ProviderUploadFeedbackError) = Some("ProviderUploadFeedbackError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum ProviderMcpSignInStartError: "_tag" {
ProviderMcpSignInError(ProviderMcpSignInError) = Some("ProviderMcpSignInError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum SubscribeVcsStatusError: "_tag" {
GitManagerError(GitManagerError) = Some("GitManagerError"),
GitPullRequestMaterializationError(GitPullRequestMaterializationError) = Some("GitPullRequestMaterializationError"),
GitCommandError(GitCommandError) = Some("GitCommandError"),
SourceControlProviderError(Box<SourceControlProviderError>) = Some("SourceControlProviderError"),
TextGenerationError(TextGenerationError) = Some("TextGenerationError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum VcsPullError: "_tag" {
GitCommandError(GitCommandError) = Some("GitCommandError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VcsRefreshStatusInput {
#[serde(deserialize_with = "de_string_2")]
pub cwd: String,
#[serde(default, skip_serializing_if = "Option::is_none")]
pub local_only: Option<bool>,
#[serde(default, skip_serializing_if = "Option::is_none")]
pub omit_result: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VcsCreateWorktreeInput2 {
#[serde(deserialize_with = "de_string_2")]
pub cwd: String,
#[serde(deserialize_with = "de_string_3")]
pub ref_name: String,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de_option_string_2_2")]
pub new_ref_name: Option<String>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de_option_string_2_2")]
pub base_ref_name: Option<String>,
pub path: (),
}

tagged_union! {
pub enum VcsInitError: "_tag" {
VcsCheckpointStorageError(VcsCheckpointStorageError) = Some("VcsCheckpointStorageError"),
VcsProcessSpawnError(VcsProcessSpawnError) = Some("VcsProcessSpawnError"),
VcsProcessExitError(VcsProcessExitError) = Some("VcsProcessExitError"),
VcsProcessTimeoutError(VcsProcessTimeoutError) = Some("VcsProcessTimeoutError"),
VcsProcessStdinWriteError(VcsProcessStdinWriteError) = Some("VcsProcessStdinWriteError"),
VcsProcessOutputReadError(VcsProcessOutputReadError) = Some("VcsProcessOutputReadError"),
VcsProcessOutputLimitError(VcsProcessOutputLimitError) = Some("VcsProcessOutputLimitError"),
VcsProcessMissingExitCodeError(VcsProcessMissingExitCodeError) = Some("VcsProcessMissingExitCodeError"),
VcsRepositoryDetectionError(VcsRepositoryDetectionError) = Some("VcsRepositoryDetectionError"),
VcsUnsupportedOperationError(VcsUnsupportedOperationError) = Some("VcsUnsupportedOperationError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum ReviewGetBranchCommitsError: "_tag" {
VcsCheckpointStorageError(VcsCheckpointStorageError) = Some("VcsCheckpointStorageError"),
VcsProcessSpawnError(VcsProcessSpawnError) = Some("VcsProcessSpawnError"),
VcsProcessExitError(VcsProcessExitError) = Some("VcsProcessExitError"),
VcsProcessTimeoutError(VcsProcessTimeoutError) = Some("VcsProcessTimeoutError"),
VcsProcessStdinWriteError(VcsProcessStdinWriteError) = Some("VcsProcessStdinWriteError"),
VcsProcessOutputReadError(VcsProcessOutputReadError) = Some("VcsProcessOutputReadError"),
VcsProcessOutputLimitError(VcsProcessOutputLimitError) = Some("VcsProcessOutputLimitError"),
VcsProcessMissingExitCodeError(VcsProcessMissingExitCodeError) = Some("VcsProcessMissingExitCodeError"),
VcsRepositoryDetectionError(VcsRepositoryDetectionError) = Some("VcsRepositoryDetectionError"),
VcsUnsupportedOperationError(VcsUnsupportedOperationError) = Some("VcsUnsupportedOperationError"),
GitCommandError(GitCommandError) = Some("GitCommandError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum TerminalOpenError: "_tag" {
TerminalCwdNotFoundError(TerminalCwdNotFoundError) = Some("TerminalCwdNotFoundError"),
TerminalCwdNotDirectoryError(TerminalCwdNotDirectoryError) = Some("TerminalCwdNotDirectoryError"),
TerminalCwdStatError(TerminalCwdStatError) = Some("TerminalCwdStatError"),
TerminalHistoryError(TerminalHistoryError) = Some("TerminalHistoryError"),
TerminalSessionLookupError(TerminalSessionLookupError) = Some("TerminalSessionLookupError"),
TerminalProviderInstanceNotFoundError(TerminalProviderInstanceNotFoundError) = Some("TerminalProviderInstanceNotFoundError"),
TerminalProviderEnvironmentError(TerminalProviderEnvironmentError) = Some("TerminalProviderEnvironmentError"),
TerminalNotRunningError(TerminalNotRunningError) = Some("TerminalNotRunningError"),
TerminalProcessChangedError(TerminalProcessChangedError) = Some("TerminalProcessChangedError"),
TerminalWriteError(TerminalWriteError) = Some("TerminalWriteError"),
TerminalResizeError(TerminalResizeError) = Some("TerminalResizeError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum PreviewOpenError: "_tag" {
PreviewSessionLookupError(PreviewSessionLookupError) = Some("PreviewSessionLookupError"),
PreviewInvalidUrlError(PreviewInvalidUrlError) = Some("PreviewInvalidUrlError"),
PreviewControlRequiredError(PreviewControlRequiredError) = Some("PreviewControlRequiredError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum PreviewClearProfileError2: "_tag" {
PreviewClearProfileError(PreviewClearProfileError) = Some("PreviewClearProfileError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscribeHtmlPreviewThemeInput {
pub thread_id: ThreadId,
pub theme: HtmlPreviewTheme,
}

tagged_union! {
pub enum PreviewStopLocalServerError2: "_tag" {
PreviewStopLocalServerError(PreviewStopLocalServerError) = Some("PreviewStopLocalServerError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscribeDiscoveredLocalServersInput {
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de_option_vec_string")]
pub configured_urls: Option<Vec<String>>,
}

tagged_union! {
pub enum DeviceConfigureError: "_tag" {
DeviceHostUnavailableError(DeviceHostUnavailableError) = Some("DeviceHostUnavailableError"),
DevicePlatformUnavailableError(DevicePlatformUnavailableError) = Some("DevicePlatformUnavailableError"),
DeviceNotFoundError(DeviceNotFoundError) = Some("DeviceNotFoundError"),
DeviceBootError(DeviceBootError) = Some("DeviceBootError"),
DeviceOperationError(DeviceOperationError) = Some("DeviceOperationError"),
DeviceActionUnavailableError(DeviceActionUnavailableError) = Some("DeviceActionUnavailableError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum DeviceEasAccountError2: "_tag" {
DeviceEasAccountError(DeviceEasAccountError) = Some("DeviceEasAccountError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum DeviceSimlockIdentityError2: "_tag" {
DeviceSimlockIdentityError(DeviceSimlockIdentityError) = Some("DeviceSimlockIdentityError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscribeServerConfigInput {
#[serde(default, skip_serializing_if = "Option::is_none")]
pub omit_keybindings: Option<bool>,
#[serde(default, skip_serializing_if = "Option::is_none")]
pub keybindings_overrides_only: Option<bool>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de_option_string")]
pub keybindings_defaults_digest: Option<String>,
#[serde(default, skip_serializing_if = "Option::is_none")]
pub sparse_settings: Option<bool>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de_option_string")]
pub settings_defaults_digest: Option<String>,
#[serde(default, skip_serializing_if = "Option::is_none")]
pub environment_themes: Option<bool>,
#[serde(default, skip_serializing_if = "Option::is_none")]
pub usage_limit_sources: Option<bool>,
#[serde(default, skip_serializing_if = "Option::is_none")]
pub host_pressure: Option<bool>,
#[serde(default, skip_serializing_if = "Option::is_none")]
pub usage_limits_command: Option<bool>,
#[serde(default, skip_serializing_if = "Option::is_none")]
pub workspace_snapshots_on_demand: Option<bool>,
#[serde(default, skip_serializing_if = "Option::is_none")]
pub provider_catalogs_on_demand: Option<bool>,
#[serde(default, skip_serializing_if = "Option::is_none")]
pub provider_catalog_digests: Option<bool>,
#[serde(default, skip_serializing_if = "Option::is_none")]
pub provider_status_deltas: Option<bool>,
#[serde(default, skip_serializing_if = "Option::is_none")]
pub model_capability_profiles: Option<bool>,
#[serde(default, skip_serializing_if = "Option::is_none")]
pub discovery_deltas: Option<bool>,
#[serde(default, skip_serializing_if = "Option::is_none")]
pub check_stamp_deltas: Option<bool>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de_option_string")]
pub known_config_digest: Option<String>,
}

tagged_union! {
pub enum SubscribeAuthAccessError: "_tag" {
AuthAccessStreamError(AuthAccessStreamError) = Some("AuthAccessStreamError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum DispatchCommandError: "_tag" {
OrchestrationV2DispatchCommandError(OrchestrationV2DispatchCommandError) = Some("OrchestrationV2DispatchCommandError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum GetWorkflowScriptError: "_tag" {
OrchestrationGetWorkflowScriptError(OrchestrationGetWorkflowScriptError) = Some("OrchestrationGetWorkflowScriptError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum GetNativeChildWorkError: "_tag" {
OrchestrationV2GetNativeChildWorkError(OrchestrationV2GetNativeChildWorkError) = Some("OrchestrationV2GetNativeChildWorkError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum StopWorkflowError: "_tag" {
OrchestrationV2StopWorkflowError(OrchestrationV2StopWorkflowError) = Some("OrchestrationV2StopWorkflowError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum ForceStopThreadError: "_tag" {
OrchestrationV2ForceStopThreadError(OrchestrationV2ForceStopThreadError) = Some("OrchestrationV2ForceStopThreadError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum GetTurnItemError: "_tag" {
OrchestrationV2GetThreadProjectionError(OrchestrationV2GetThreadProjectionError) = Some("OrchestrationV2GetThreadProjectionError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum GetTurnDiffError: "_tag" {
OrchestrationGetTurnDiffError(OrchestrationGetTurnDiffError) = Some("OrchestrationGetTurnDiffError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum GetFullThreadDiffError: "_tag" {
OrchestrationGetFullThreadDiffError(OrchestrationGetFullThreadDiffError) = Some("OrchestrationGetFullThreadDiffError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum SearchThreadsError: "_tag" {
OrchestrationSearchThreadsError(OrchestrationSearchThreadsError) = Some("OrchestrationSearchThreadsError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum SearchThreadError: "_tag" {
OrchestrationV2SearchThreadError(OrchestrationV2SearchThreadError) = Some("OrchestrationV2SearchThreadError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum GetArchivedShellSnapshotError: "_tag" {
OrchestrationV2GetShellSnapshotError(OrchestrationV2GetShellSnapshotError) = Some("OrchestrationV2GetShellSnapshotError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum LaunchThreadError: "_tag" {
OrchestrationV2ThreadLaunchError(OrchestrationV2ThreadLaunchError) = Some("OrchestrationV2ThreadLaunchError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
}
}

tagged_union! {
pub enum SubscribeCommandOutputError: "_tag" {
OrchestrationV2CommandOutputError(OrchestrationV2CommandOutputError) = Some("OrchestrationV2CommandOutputError"),
EnvironmentAuthorizationError(EnvironmentAuthorizationError) = Some("EnvironmentAuthorizationError"),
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

fn de_option_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
let mut value = de::some(d)?;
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
check::text(v, &[Rule::TrimAscii, Rule::NonBlank])?;
Ok(())
}

fn de_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
let mut value = <String>::deserialize(d)?;
check_string_3(&mut value).map_err(D::Error::custom)?;
Ok(value)
}

fn check_option_string_2(v: &mut Option<String>) -> check::Checked {
if let Some(x0) = v.as_mut() {
check::text(x0, &[Rule::TrimAscii, Rule::NonBlank])?;
}
Ok(())
}

fn de_option_string_2_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
let mut value = <Option<String>>::deserialize(d)?;
check_option_string_2(&mut value).map_err(D::Error::custom)?;
Ok(value)
}

fn check_option_vec_string(v: &mut Option<Vec<String>>) -> check::Checked {
if let Some(x0) = v.as_mut() {
check::max_items(x0.len(), 32)?;
for x1 in x0.iter_mut() {
check::text(x1, &[Rule::Trim, Rule::NonBlank, Rule::Max(2048)])?;
}
}
Ok(())
}

fn de_option_vec_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<String>>, D::Error> {
let mut value = <Option<Vec<String>>>::deserialize(d)?;
check_option_vec_string(&mut value).map_err(D::Error::custom)?;
Ok(value)
}
