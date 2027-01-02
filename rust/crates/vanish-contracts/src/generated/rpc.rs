use crate::check::{self, Rule};
use crate::de;
use crate::lit;
#[allow(unused_imports)]
use crate::*;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

tagged_union! {
pub enum ThreadWorkspaceDestination: "type" {
Project(ThreadWorkspaceDestinationProject) = Some("project"),
Scratch(ThreadWorkspaceDestinationScratch) = Some("scratch"),
Directory(ThreadWorkspaceDestinationDirectory) = Some("directory"),
ProjectDirectory(ThreadWorkspaceDestinationProjectDirectory) = Some("project-directory"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct ThreadWorkspaceDestinationProject {
    pub r#type: lit::Project,
    pub project_id: ProjectId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct ThreadWorkspaceDestinationScratch {
    pub r#type: lit::Scratch,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct ThreadWorkspaceDestinationDirectory {
    pub r#type: lit::Directory,
    #[serde(deserialize_with = "de_string")]
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct ThreadWorkspaceDestinationProjectDirectory {
    pub r#type: lit::ProjectDirectory,
    #[serde(deserialize_with = "de_string")]
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct ServerProbeOutput {
    /// Older servers report only the time.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub environment_id: Option<EnvironmentId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub server_time: Option<String>,
}

tagged_union! {
pub enum ServerGetConfigError: "_tag" {
KeybindingsConfigParseError(KeybindingsConfigError) = Some("KeybindingsConfigParseError"),
ServerSettingsError(Box<ServerSettingsError>) = Some("ServerSettingsError"),
}
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct ServerRefreshProvidersInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_id: Option<ProviderInstanceId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fresh: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_models: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits_only: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub omit_providers: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct ServerUpdateSettingsInput {
    pub patch: ClientServerSettingsPatch,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub provider_instance_mutation: Option<ProviderInstanceMutation>,
}

pub type ThreadHandoffOptionsInput = OrchestrationV2GetNativeChildWorkInput;

/// The turn and the last instruction when the user asked where this thread could go.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct ThreadHandoffBoundary {
    pub run_id: RunId,
    pub instruction_revision: i64,
}

/// A separate method keeps older servers from mistaking a scheduled move for an immediate one.
#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct ThreadHandoffScheduleInput {
    pub thread_id: ThreadId,
    pub target: ThreadHandoffTarget,
    pub boundary: ThreadHandoffBoundary,
    pub stop_first: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation_prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_revision: Option<String>,
}

/// A local estimate before compression, Git history, messages or attachments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct ThreadHandoffPreview {
    pub estimated_bytes: u64,
    pub untracked: Vec<String>,
    pub untracked_count: u64,
    pub omissions: Vec<String>,
    /// Covers the current instruction and all untracked paths, including those beyond the sample.
    pub revision: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct ThreadHandoffOptionsOutput {
    /// A partial list, with unavailable rows for machines that have not yet answered.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub checking: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<ThreadHandoffPreview>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boundary: Option<ThreadHandoffBoundary>,
    pub options: Vec<ThreadHandoffOptionsOutputOptionsItem>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub scratch: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct ThreadHandoffOptionsOutputOptionsItem {
    pub environment_id: EnvironmentId,
    pub label: String,
    #[serde(deserialize_with = "de::required")]
    pub project_id: Option<ProjectId>,
    #[serde(deserialize_with = "de::required")]
    pub reason: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub project_selection_required: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub project_choices: Option<Vec<ThreadHandoffOptionsOutputOptionsItemProjectChoicesItem>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub targets: Option<Vec<ThreadHandoffTarget>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_instance_id: Option<ProviderInstanceId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct ThreadHandoffOptionsOutputOptionsItemProjectChoicesItem {
    pub id: ProjectId,
    #[serde(deserialize_with = "de_string")]
    pub title: String,
    #[serde(deserialize_with = "de_string")]
    pub workspace_root: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct ThreadHandoffStartInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation_prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<ThreadHandoffTarget>,
    pub thread_id: ThreadId,
    pub environment_id: EnvironmentId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<ProjectId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_item_id: Option<TurnItemId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct ThreadHandoffCancelInput {
    pub thread_id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_item_id: Option<TurnItemId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub handoff_id: Option<String>,
}

tagged_union! {
pub enum ProjectCloneStartError: "_tag" {
SourceControlRepositoryError(SourceControlRepositoryError) = Some("SourceControlRepositoryError"),
OrchestrationDispatchCommandError(OrchestrationDispatchCommandError) = Some("OrchestrationDispatchCommandError"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct ThreadsMoveWorkspaceInput {
    pub thread_id: ThreadId,
    pub target: ThreadWorkspaceDestination,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct ThreadsMoveWorkspaceOutput {
    pub project_id: ProjectId,
    #[serde(deserialize_with = "de_string")]
    pub cwd: String,
}

tagged_union! {
pub enum ShellOpenInEditorError: "_tag" {
ExternalLauncherUnsupportedEditorError(ExternalLauncherUnsupportedEditorError) = Some("ExternalLauncherUnsupportedEditorError"),
ExternalLauncherCommandNotFoundError(ExternalLauncherCommandNotFoundError) = Some("ExternalLauncherCommandNotFoundError"),
ExternalLauncherUnsupportedTargetError(ExternalLauncherUnsupportedTargetError) = Some("ExternalLauncherUnsupportedTargetError"),
ExternalLauncherRevealTargetMissingError(ExternalLauncherRevealTargetMissingError) = Some("ExternalLauncherRevealTargetMissingError"),
ExternalLauncherNoDesktopSessionError(ExternalLauncherNoDesktopSessionError) = Some("ExternalLauncherNoDesktopSessionError"),
ExternalLauncherBrowserSpawnError(ExternalLauncherBrowserSpawnError) = Some("ExternalLauncherBrowserSpawnError"),
ExternalLauncherEditorSpawnError(ExternalLauncherEditorSpawnError) = Some("ExternalLauncherEditorSpawnError"),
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
AssetSigningKeyLoadError(AssetSigningKeyLoadError) = Some("AssetSigningKeyLoadError"),
}
}

tagged_union! {
pub enum SubscribeVcsStatusError: "_tag" {
GitManagerError(GitManagerError) = Some("GitManagerError"),
GitCommandError(GitCommandError) = Some("GitCommandError"),
SourceControlProviderError(Box<SourceControlProviderError>) = Some("SourceControlProviderError"),
TextGenerationError(TextGenerationError) = Some("TextGenerationError"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct VcsRefreshStatusInput {
    #[serde(deserialize_with = "de_string_2")]
    pub cwd: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_only: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub omit_result: Option<bool>,
}

tagged_union! {
pub enum VcsInitError: "_tag" {
VcsCheckpointStorageError(VcsCheckpointStorageError) = Some("VcsCheckpointStorageError"),
VcsProcessSpawnError(VcsProcessSpawnError) = Some("VcsProcessSpawnError"),
VcsProcessExitError(VcsProcessExitError) = Some("VcsProcessExitError"),
VcsProcessTimeoutError(VcsProcessTimeoutError) = Some("VcsProcessTimeoutError"),
VcsProcessOutputReadError(VcsProcessOutputReadError) = Some("VcsProcessOutputReadError"),
VcsProcessOutputLimitError(VcsProcessOutputLimitError) = Some("VcsProcessOutputLimitError"),
VcsProcessMissingExitCodeError(VcsProcessMissingExitCodeError) = Some("VcsProcessMissingExitCodeError"),
VcsRepositoryDetectionError(VcsRepositoryDetectionError) = Some("VcsRepositoryDetectionError"),
VcsUnsupportedOperationError(VcsUnsupportedOperationError) = Some("VcsUnsupportedOperationError"),
}
}

tagged_union! {
pub enum ReviewGetBranchCommitsError: "_tag" {
VcsCheckpointStorageError(VcsCheckpointStorageError) = Some("VcsCheckpointStorageError"),
VcsProcessSpawnError(VcsProcessSpawnError) = Some("VcsProcessSpawnError"),
VcsProcessExitError(VcsProcessExitError) = Some("VcsProcessExitError"),
VcsProcessTimeoutError(VcsProcessTimeoutError) = Some("VcsProcessTimeoutError"),
VcsProcessOutputReadError(VcsProcessOutputReadError) = Some("VcsProcessOutputReadError"),
VcsProcessOutputLimitError(VcsProcessOutputLimitError) = Some("VcsProcessOutputLimitError"),
VcsProcessMissingExitCodeError(VcsProcessMissingExitCodeError) = Some("VcsProcessMissingExitCodeError"),
VcsRepositoryDetectionError(VcsRepositoryDetectionError) = Some("VcsRepositoryDetectionError"),
VcsUnsupportedOperationError(VcsUnsupportedOperationError) = Some("VcsUnsupportedOperationError"),
GitCommandError(GitCommandError) = Some("GitCommandError"),
}
}

tagged_union! {
pub enum TerminalOpenError: "_tag" {
TerminalCwdNotFoundError(TerminalCwdNotFoundError) = Some("TerminalCwdNotFoundError"),
TerminalCwdNotDirectoryError(TerminalCwdNotDirectoryError) = Some("TerminalCwdNotDirectoryError"),
TerminalCwdStatError(TerminalCwdStatError) = Some("TerminalCwdStatError"),
TerminalHistoryError(TerminalHistoryError) = Some("TerminalHistoryError"),
TerminalSessionLookupError(TerminalSessionLookupError) = Some("TerminalSessionLookupError"),
TerminalNotRunningError(TerminalNotRunningError) = Some("TerminalNotRunningError"),
TerminalProcessChangedError(TerminalProcessChangedError) = Some("TerminalProcessChangedError"),
TerminalWriteError(TerminalWriteError) = Some("TerminalWriteError"),
TerminalResizeError(TerminalResizeError) = Some("TerminalResizeError"),
}
}

tagged_union! {
pub enum PreviewOpenError: "_tag" {
PreviewSessionLookupError(PreviewSessionLookupError) = Some("PreviewSessionLookupError"),
PreviewInvalidUrlError(PreviewInvalidUrlError) = Some("PreviewInvalidUrlError"),
}
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct SubscribeDiscoveredLocalServersInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_string"
    )]
    pub configured_urls: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct SubscribeServerConfigInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_sessions: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub omit_keybindings: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_pressure: Option<bool>,
    /// Ask for alerts and readings while needed. Older clients need continuous readings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_pressure_on_demand: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_snapshots_on_demand: Option<bool>,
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

fn check_string_2(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::NonBlank])?;
    Ok(())
}

fn de_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_2(&mut value).map_err(D::Error::custom)?;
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
