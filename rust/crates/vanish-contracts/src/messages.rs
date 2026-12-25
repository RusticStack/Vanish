//! What the errors say to people and agents.

use std::fmt;

use crate::*;

macro_rules! error_message {
    ($name:ident, |$this:ident, $f:ident| $body:expr) => {
        impl fmt::Display for $name {
            fn fmt(&self, $f: &mut fmt::Formatter<'_>) -> fmt::Result {
                #[allow(unused_variables)]
                let $this = self;
                $body
            }
        }

        impl std::error::Error for $name {}
    };
}

fn secret_request_message(reason: SecretRequestFailureReason) -> &'static str {
    match reason {
        SecretRequestFailureReason::LoadFailed => "Could not load the secret request.",
        SecretRequestFailureReason::NotFound => "This secret request no longer exists.",
        SecretRequestFailureReason::AlreadyAnswered => "This secret request was already answered.",
        SecretRequestFailureReason::FieldsMismatch => {
            "This request asks for different values. Update the app and try again."
        }
        SecretRequestFailureReason::AgentStopped => {
            "The agent that asked has stopped, so this secret can't be used."
        }
        SecretRequestFailureReason::StoreFailed => "Could not store the secret.",
        SecretRequestFailureReason::RecordFailed => {
            "Saved the secret, but could not update the request."
        }
        SecretRequestFailureReason::InvalidRef => "That secretRef is not valid.",
        SecretRequestFailureReason::ReadFailed => "Could not read the secret.",
        SecretRequestFailureReason::RefUnavailable => {
            "That secretRef was already used or does not exist. Ask the user again with request_secret."
        }
        SecretRequestFailureReason::RefExpired => {
            "That secretRef expired. Ask the user again with request_secret."
        }
        SecretRequestFailureReason::ConsumeFailed => "Could not use that secretRef. Try again.",
        SecretRequestFailureReason::NotAFileRequest => {
            "The user did not save this secret for shell use. Ask again with request_secret and delivery: \"file\"."
        }
    }
}

error_message!(TerminalCwdNotFoundError, |this, f| {
    write!(
        f,
        "Terminal folder does not exist: {}. Restore the folder at this path before retrying.",
        this.cwd
    )
});
error_message!(TerminalCwdNotDirectoryError, |this, f| {
    write!(f, "Terminal cwd is not a directory: {}", this.cwd)
});
error_message!(TerminalCwdStatError, |this, f| {
    write!(f, "Failed to access terminal cwd: {}", this.cwd)
});
error_message!(TerminalHistoryError, |this, f| {
    write!(
        f,
        "Failed to {} terminal history for thread: {}, terminal: {}",
        this.operation, this.thread_id, this.terminal_id
    )
});
error_message!(TerminalSessionLookupError, |this, f| {
    write!(
        f,
        "Unknown terminal thread: {}, terminal: {}",
        this.thread_id, this.terminal_id
    )
});
error_message!(TerminalProviderInstanceNotFoundError, |this, f| {
    write!(
        f,
        "Provider instance is not available: {}",
        this.provider_instance_id
    )
});
error_message!(TerminalProviderEnvironmentError, |this, f| {
    write!(
        f,
        "Could not prepare the terminal environment for provider instance: {}",
        this.provider_instance_id
    )
});
error_message!(TerminalNotRunningError, |this, f| {
    write!(
        f,
        "Terminal is not running for thread: {}, terminal: {}",
        this.thread_id, this.terminal_id
    )
});
error_message!(TerminalProcessChangedError, |this, f| f.write_str(""));
error_message!(TerminalWriteError, |this, f| {
    write!(
        f,
        "Failed to write to terminal for thread: {}, terminal: {}, PID: {}",
        this.thread_id, this.terminal_id, this.terminal_pid
    )
});
error_message!(TerminalResizeError, |this, f| {
    write!(
        f,
        "Failed to resize terminal for thread: {}, terminal: {}, PID: {} to {}x{}",
        this.thread_id, this.terminal_id, this.terminal_pid, this.cols, this.rows
    )
});
error_message!(ProviderMcpSignInError, |this, f| {
    f.write_str(&this.detail)
});
error_message!(ProviderSetupError, |this, f| f.write_str(&this.detail));
error_message!(PersistChatAttachmentsError, |this, f| {
    f.write_str(&this.message)
});
error_message!(OrchestrationGetFullThreadDiffError, |this, f| {
    f.write_str(&this.message)
});
error_message!(OrchestrationGetTurnDiffError, |this, f| {
    f.write_str(&this.message)
});
error_message!(KeybindingsConfigError, |this, f| {
    write!(
        f,
        "Unable to parse keybindings config at {}: {}",
        this.config_path, this.detail
    )
});
error_message!(ServerProviderUpdateError, |this, f| {
    write!(
        f,
        "Provider update failed for {}: {}",
        this.provider, this.reason
    )
});
error_message!(DatabaseReclaimError, |this, f| {
    f.write_str(&this.reason)
});
error_message!(ServerSettingsError, |this, f| {
    match this.operation {
        ServerSettingsOperation::WriteManagedSetting => write!(
            f,
            "{} is managed by {} and cannot be changed.",
            this.managed_setting.as_deref().unwrap_or("This setting"),
            this.managed_by.as_deref().unwrap_or("your organization")
        ),
        ServerSettingsOperation::UseDisallowedProvider => {
            let label = this
                .provider_label
                .as_deref()
                .or(this.provider_instance_id.as_deref())
                .unwrap_or("this");
            match &this.managed_by {
                Some(organization) => write!(f, "{organization}'s")?,
                None => f.write_str("Your organization")?,
            }
            write!(f, " policy does not allow the {label} provider.")
        }
        operation => {
            write!(f, "Server settings {operation} failed")?;
            if let Some(instance) = &this.provider_instance_id {
                write!(f, " for provider {instance}")?;
            }
            if let Some(variable) = &this.environment_variable {
                write!(f, " and environment variable {variable}")?;
            }
            write!(f, " at {}.", this.settings_path)
        }
    }
});
error_message!(AgentToolsListError, |this, f| {
    f.write_str(&this.message)
});
error_message!(GitCommandError, |this, f| {
    write!(
        f,
        "Git command failed in {} ({}): {}",
        this.operation, this.cwd, this.detail
    )?;
    match this.reason {
        Some(reason) => write!(f, " ({reason})"),
        None => Ok(()),
    }
});
error_message!(GitManagerError, |this, f| {
    write!(
        f,
        "Git manager failed in {}: {}",
        this.operation, this.detail
    )
});
error_message!(GitPullRequestMaterializationError, |this, f| {
    write!(
        f,
        "Failed to materialize pull request #{} branch {} as {}.",
        this.pull_request_number, this.head_branch, this.local_branch
    )
});
error_message!(SourceControlProviderError, |this, f| {
    write!(
        f,
        "Source control provider {} failed in {}: {}",
        this.provider, this.operation, this.detail
    )
});
error_message!(TextGenerationError, |this, f| {
    write!(
        f,
        "Text generation failed in {}: {}",
        this.operation, this.detail
    )
});
error_message!(VcsCheckpointStorageError, |this, f| {
    write!(f, "Could not {} checkpoint objects.", this.stage)
});
error_message!(VcsProcessSpawnError, |this, f| {
    write!(
        f,
        "VCS process failed to spawn in {}: {} ({})",
        this.operation, this.command, this.cwd
    )
});
error_message!(VcsProcessExitError, |this, f| {
    write!(
        f,
        "VCS process failed in {}: {} ({}) exited with {} - {}",
        this.operation, this.command, this.cwd, this.exit_code, this.detail
    )
});
error_message!(VcsProcessTimeoutError, |this, f| {
    write!(
        f,
        "VCS process timed out in {}: {} ({}) after {}ms",
        this.operation, this.command, this.cwd, this.timeout_ms
    )
});
error_message!(VcsProcessStdinWriteError, |this, f| {
    write!(
        f,
        "VCS process failed to write {} bytes to stdin in {}: {} ({})",
        this.stdin_bytes, this.operation, this.command, this.cwd
    )
});
error_message!(VcsProcessOutputReadError, |this, f| {
    write!(
        f,
        "VCS process failed to read {} in {}: {} ({})",
        this.stream, this.operation, this.command, this.cwd
    )
});
error_message!(VcsProcessOutputLimitError, |this, f| {
    write!(
        f,
        "VCS process {} produced {} bytes in {}: {} ({}), exceeding the {} byte limit",
        this.stream, this.observed_bytes, this.operation, this.command, this.cwd, this.max_bytes
    )
});
error_message!(VcsProcessMissingExitCodeError, |this, f| {
    write!(
        f,
        "VCS process completed without an exit code in {}: {} ({})",
        this.operation, this.command, this.cwd
    )
});
error_message!(VcsRepositoryDetectionError, |this, f| {
    write!(
        f,
        "VCS repository detection failed in {}: {} - {}",
        this.operation, this.cwd, this.detail
    )
});
error_message!(VcsUnsupportedOperationError, |this, f| {
    write!(
        f,
        "VCS operation is unsupported for {} in {}: {}",
        this.kind, this.operation, this.detail
    )
});
error_message!(SourceControlRepositoryError, |this, f| {
    write!(
        f,
        "Source control repository operation {} failed for {}: {}",
        this.operation, this.provider, this.detail
    )
});
error_message!(OrchestrationDispatchCommandError, |this, f| {
    f.write_str(&this.message)
});
error_message!(OrchestrationV2CommandOutputError, |this, f| {
    f.write_str(&this.message)
});
error_message!(OrchestrationV2DispatchCommandError, |this, f| {
    f.write_str(&this.message)
});
error_message!(OrchestrationV2ForceStopThreadError, |this, f| {
    f.write_str(if this.reason.is_some() {
        "A new turn started, so nothing was force stopped."
    } else {
        "Failed to force stop the agent."
    })
});
error_message!(OrchestrationV2GetNativeChildWorkError, |this, f| {
    f.write_str("Failed to read the subagent's work.")
});
error_message!(OrchestrationV2GetShellSnapshotError, |this, f| {
    f.write_str(&this.message)
});
error_message!(OrchestrationV2GetThreadProjectionError, |this, f| {
    f.write_str(&this.message)
});
error_message!(OrchestrationV2SearchThreadError, |this, f| {
    f.write_str("Could not search this thread. Please retry.")
});
error_message!(OrchestrationV2StopWorkflowError, |this, f| {
    f.write_str(match this.reason {
        OrchestrationV2StopWorkflowErrorReason::NotRunning => "This workflow is no longer running.",
        OrchestrationV2StopWorkflowErrorReason::Unsupported => {
            "This provider cannot stop a workflow."
        }
        OrchestrationV2StopWorkflowErrorReason::Unavailable => {
            "This workflow has no live provider task."
        }
        OrchestrationV2StopWorkflowErrorReason::StopFailed => "Failed to stop the workflow.",
    })
});
error_message!(OrchestrationV2ThreadLaunchError, |this, f| {
    f.write_str(&this.message)
});
error_message!(ThreadHandoffError, |this, f| f.write_str(&this.message));
error_message!(OrchestrationSearchThreadsError, |this, f| {
    f.write_str(&this.message)
});
error_message!(ExternalLauncherBrowserSpawnError, |this, f| {
    write!(
        f,
        "Failed to launch browser target '{}' with '{}",
        this.target, this.command
    )?;
    for arg in &this.args {
        write!(f, " {arg}")?;
    }
    f.write_str("'")
});
error_message!(ExternalLauncherCommandNotFoundError, |this, f| {
    write!(f, "Editor command not found: {}", this.command)
});
error_message!(ExternalLauncherEditorSpawnError, |this, f| {
    write!(
        f,
        "Failed to launch '{}' in {} with '{}",
        this.target, this.editor, this.command
    )?;
    for arg in &this.args {
        write!(f, " {arg}")?;
    }
    f.write_str("'")
});
error_message!(ExternalLauncherUnknownEditorError, |this, f| {
    write!(f, "Unknown editor: {}", this.editor)
});
error_message!(ExternalLauncherUnsupportedEditorError, |this, f| {
    write!(f, "Unsupported editor: {}", this.editor)
});
error_message!(ExternalLauncherUnsupportedTargetError, |this, f| {
    write!(
        f,
        "{} cannot open a path containing line breaks or double quotes",
        this.editor
    )
});
error_message!(ExternalLauncherRevealTargetMissingError, |this, f| {
    write!(f, "No file or folder exists at {}", this.target)
});
error_message!(ExternalLauncherNoDesktopSessionError, |this, f| {
    f.write_str("File Explorer cannot open because the Vanish server runs outside the Windows desktop session")
});
error_message!(ProjectListEntriesError, |this, f| {
    f.write_str(&this.message)
});
error_message!(ProjectMutationError, |this, f| {
    f.write_str(&this.message)
});
error_message!(ProjectReadFileError, |this, f| {
    f.write_str(&this.message)
});
error_message!(ProjectSearchContentsError, |this, f| {
    f.write_str(&this.message)
});
error_message!(ProjectSearchEntriesError, |this, f| {
    f.write_str(&this.message)
});
error_message!(ProjectWriteFileError, |this, f| {
    f.write_str(&this.message)
});
error_message!(TaskFolderError, |this, f| f.write_str(&this.detail));
error_message!(WorkspaceFoldersError, |this, f| {
    f.write_str(&this.detail)
});
error_message!(FilesystemBrowseError, |this, f| {
    f.write_str(&this.message)
});
error_message!(AssetWorkspaceContextNotFoundError, |this, f| {
    f.write_str("Workspace context was not found.")
});
error_message!(AssetWorkspaceContextResolutionError, |this, f| {
    f.write_str("Failed to resolve workspace context.")
});
error_message!(AssetWorkspaceRootNormalizationError, |this, f| {
    f.write_str("Failed to normalize the workspace root.")
});
error_message!(AssetWorkspacePathValidationError, |this, f| {
    f.write_str("Workspace file path must be relative to the project root.")
});
error_message!(AssetPreviewTypeValidationError, |this, f| {
    f.write_str(match this.resource {
        AssetResource::MediaFile(_) | AssetResource::DraftWorkspaceFile(_) => {
            "Only images, videos, audio, HTML, and PDF files can be previewed."
        }
        _ => "Only browser documents and images can be previewed.",
    })
});
error_message!(AssetWorkspaceAssetInspectionError, |this, f| {
    f.write_str(match this.resource {
        AssetResource::MediaFile(_) => "Failed to inspect the media file.",
        _ => "Failed to inspect the workspace asset.",
    })
});
error_message!(AssetWorkspaceAssetNotFoundError, |this, f| {
    f.write_str(match this.resource {
        AssetResource::MediaFile(_) => "Media file was not found.",
        AssetResource::ToolOutputImage(_) => "Tool output image was not found.",
        _ => "Workspace asset was not found.",
    })
});
error_message!(AssetWorkspaceResolutionError, |this, f| {
    f.write_str("Failed to resolve workspace.")
});
error_message!(AssetAttachmentNotFoundError, |this, f| {
    f.write_str("Attachment was not found.")
});
error_message!(AssetProjectFaviconResolutionError, |this, f| {
    f.write_str("Failed to resolve project favicon.")
});
error_message!(AssetProjectFaviconInspectionError, |this, f| {
    f.write_str("Failed to inspect the project favicon.")
});
error_message!(AssetProjectFaviconNotFoundError, |this, f| {
    f.write_str("Project favicon was not found.")
});
error_message!(AssetSourceControlMediaUrlValidationError, |this, f| {
    f.write_str(
        "Only media a source control host keeps behind a credential can be fetched with one.",
    )
});
error_message!(AssetSigningKeyLoadError, |this, f| {
    f.write_str("Failed to load the asset signing key.")
});
error_message!(AttachmentUploadSigningKeyError, |this, f| {
    f.write_str("Failed to load the attachment upload signing key.")
});
error_message!(PreviewClearProfileError, |this, f| {
    f.write_str("The environment could not delete this browser profile's data.")
});
error_message!(PreviewControlRequiredError, |this, f| {
    f.write_str("Take control of the server browser and use its viewer controls.")
});
error_message!(PreviewSessionLookupError, |this, f| {
    write!(
        f,
        "Unknown preview session: thread={}, tab={}",
        this.thread_id, this.tab_id
    )
});
error_message!(PreviewInvalidUrlError, |this, f| {
    write!(f, "Invalid preview URL ({}", this.reason)?;
    if let Some(protocol) = &this.protocol {
        write!(f, ": {protocol}")?;
    }
    write!(
        f,
        "; input length {}). Use an http(s) URL or a schemeless host such as localhost:5173. With preview_open, omit url when creating a new tab to open a blank tab.",
        this.input_length
    )
});
error_message!(PreviewStopLocalServerError, |this, f| {
    f.write_str(match this.reason {
            PreviewStopLocalServerErrorReason::NotFound => "This server is no longer running.",
            PreviewStopLocalServerErrorReason::SharedGroup => "This server shares a process group with Vanish, an agent, or a terminal shell, so it can't be stopped on its own.",
            PreviewStopLocalServerErrorReason::Unsupported => "Stopping servers is not supported on this environment's platform.",
            PreviewStopLocalServerErrorReason::SignalFailed => "The server's processes could not be signaled.",
        })
});
error_message!(PreviewAutomationUnavailableError, |this, f| {
    write!(
        f,
        "MCP credential does not grant the {} capability: browser preview tools are off for this thread. Do not retry them. To check a page, use a headless browser from the shell, such as Playwright, or curl. The user can turn on \"Agent browser access\" in Settings; it applies when the agent session next starts.",
        this.capability
    )
});
error_message!(UsageReadError, |this, f| {
    write!(f, "Usage read failed ({}): {}", this.reason, this.detail)
});
error_message!(ScheduledTaskError, |this, f| f.write_str(&this.message));
error_message!(OrcaError, |this, f| f.write_str(&this.message));
error_message!(QuitEffectsError, |this, f| f.write_str(&this.message));
error_message!(BackgroundServiceError, |this, f| f.write_str(&this.message));
error_message!(PeersPassOnError, |this, f| f.write_str(&this.message));
error_message!(WorkflowRequestError, |this, f| {
    f.write_str(&this.message)
});
error_message!(SecretRequestError, |this, f| {
    f.write_str(secret_request_message(this.reason))
});
error_message!(TerminalCwdError, |this, f| match this {
    TerminalCwdError::TerminalCwdNotFoundError(error) => fmt::Display::fmt(error, f),
    TerminalCwdError::TerminalCwdNotDirectoryError(error) => fmt::Display::fmt(error, f),
    TerminalCwdError::TerminalCwdStatError(error) => fmt::Display::fmt(error, f),
});
error_message!(TerminalError, |this, f| match this {
    TerminalError::TerminalCwdError(error) => fmt::Display::fmt(error, f),
    TerminalError::TerminalHistoryError(error) => fmt::Display::fmt(error, f),
    TerminalError::TerminalSessionLookupError(error) => fmt::Display::fmt(error, f),
    TerminalError::TerminalProviderInstanceNotFoundError(error) => fmt::Display::fmt(error, f),
    TerminalError::TerminalProviderEnvironmentError(error) => fmt::Display::fmt(error, f),
    TerminalError::TerminalNotRunningError(error) => fmt::Display::fmt(error, f),
    TerminalError::TerminalProcessChangedError(error) => fmt::Display::fmt(error, f),
    TerminalError::TerminalWriteError(error) => fmt::Display::fmt(error, f),
    TerminalError::TerminalResizeError(error) => fmt::Display::fmt(error, f),
});
error_message!(VcsError, |this, f| match this {
    VcsError::VcsCheckpointStorageError(error) => fmt::Display::fmt(error, f),
    VcsError::VcsProcessSpawnError(error) => fmt::Display::fmt(error, f),
    VcsError::VcsProcessExitError(error) => fmt::Display::fmt(error, f),
    VcsError::VcsProcessTimeoutError(error) => fmt::Display::fmt(error, f),
    VcsError::VcsProcessStdinWriteError(error) => fmt::Display::fmt(error, f),
    VcsError::VcsProcessOutputReadError(error) => fmt::Display::fmt(error, f),
    VcsError::VcsProcessOutputLimitError(error) => fmt::Display::fmt(error, f),
    VcsError::VcsProcessMissingExitCodeError(error) => fmt::Display::fmt(error, f),
    VcsError::VcsRepositoryDetectionError(error) => fmt::Display::fmt(error, f),
    VcsError::VcsUnsupportedOperationError(error) => fmt::Display::fmt(error, f),
});
error_message!(DeviceError, |this, f| f.write_str(&this.message));
error_message!(PreviewError, |this, f| match this {
    PreviewError::PreviewSessionLookupError(error) => fmt::Display::fmt(error, f),
    PreviewError::PreviewInvalidUrlError(error) => fmt::Display::fmt(error, f),
    PreviewError::PreviewControlRequiredError(error) => fmt::Display::fmt(error, f),
});
error_message!(ServerGetConfigError, |this, f| match this {
    ServerGetConfigError::KeybindingsConfigParseError(error) => fmt::Display::fmt(error, f),
    ServerGetConfigError::ServerSettingsError(error) => fmt::Display::fmt(error, f),
});
error_message!(ToolsListError, |this, f| match this {
    ToolsListError::AgentToolsListError(error) => fmt::Display::fmt(error, f),
    ToolsListError::ServerSettingsError(error) => fmt::Display::fmt(error, f),
});
error_message!(ProjectCloneStartError, |this, f| match this {
    ProjectCloneStartError::SourceControlRepositoryError(error) => fmt::Display::fmt(error, f),
    ProjectCloneStartError::OrchestrationDispatchCommandError(error) => fmt::Display::fmt(error, f),
});
error_message!(ShellOpenInEditorError, |this, f| match this {
    ShellOpenInEditorError::ExternalLauncherUnknownEditorError(error) =>
        fmt::Display::fmt(error, f),
    ShellOpenInEditorError::ExternalLauncherUnsupportedEditorError(error) =>
        fmt::Display::fmt(error, f),
    ShellOpenInEditorError::ExternalLauncherCommandNotFoundError(error) =>
        fmt::Display::fmt(error, f),
    ShellOpenInEditorError::ExternalLauncherUnsupportedTargetError(error) =>
        fmt::Display::fmt(error, f),
    ShellOpenInEditorError::ExternalLauncherRevealTargetMissingError(error) =>
        fmt::Display::fmt(error, f),
    ShellOpenInEditorError::ExternalLauncherNoDesktopSessionError(error) =>
        fmt::Display::fmt(error, f),
    ShellOpenInEditorError::ExternalLauncherBrowserSpawnError(error) => fmt::Display::fmt(error, f),
    ShellOpenInEditorError::ExternalLauncherEditorSpawnError(error) => fmt::Display::fmt(error, f),
});
error_message!(AssetsCreateUrlError, |this, f| match this {
    AssetsCreateUrlError::AssetWorkspaceContextNotFoundError(error) => fmt::Display::fmt(error, f),
    AssetsCreateUrlError::AssetWorkspaceContextResolutionError(error) =>
        fmt::Display::fmt(error, f),
    AssetsCreateUrlError::AssetWorkspaceRootNormalizationError(error) =>
        fmt::Display::fmt(error, f),
    AssetsCreateUrlError::AssetWorkspacePathValidationError(error) => fmt::Display::fmt(error, f),
    AssetsCreateUrlError::AssetPreviewTypeValidationError(error) => fmt::Display::fmt(error, f),
    AssetsCreateUrlError::AssetWorkspaceAssetInspectionError(error) => fmt::Display::fmt(error, f),
    AssetsCreateUrlError::AssetWorkspaceAssetNotFoundError(error) => fmt::Display::fmt(error, f),
    AssetsCreateUrlError::AssetWorkspaceResolutionError(error) => fmt::Display::fmt(error, f),
    AssetsCreateUrlError::AssetAttachmentNotFoundError(error) => fmt::Display::fmt(error, f),
    AssetsCreateUrlError::AssetProjectFaviconResolutionError(error) => fmt::Display::fmt(error, f),
    AssetsCreateUrlError::AssetProjectFaviconInspectionError(error) => fmt::Display::fmt(error, f),
    AssetsCreateUrlError::AssetProjectFaviconNotFoundError(error) => fmt::Display::fmt(error, f),
    AssetsCreateUrlError::AssetGitHubMediaUrlValidationError(error) => fmt::Display::fmt(error, f),
    AssetsCreateUrlError::AssetSigningKeyLoadError(error) => fmt::Display::fmt(error, f),
});
error_message!(SubscribeVcsStatusError, |this, f| match this {
    SubscribeVcsStatusError::GitManagerError(error) => fmt::Display::fmt(error, f),
    SubscribeVcsStatusError::GitPullRequestMaterializationError(error) =>
        fmt::Display::fmt(error, f),
    SubscribeVcsStatusError::GitCommandError(error) => fmt::Display::fmt(error, f),
    SubscribeVcsStatusError::SourceControlProviderError(error) => fmt::Display::fmt(error, f),
    SubscribeVcsStatusError::TextGenerationError(error) => fmt::Display::fmt(error, f),
});
error_message!(VcsInitError, |this, f| match this {
    VcsInitError::VcsCheckpointStorageError(error) => fmt::Display::fmt(error, f),
    VcsInitError::VcsProcessSpawnError(error) => fmt::Display::fmt(error, f),
    VcsInitError::VcsProcessExitError(error) => fmt::Display::fmt(error, f),
    VcsInitError::VcsProcessTimeoutError(error) => fmt::Display::fmt(error, f),
    VcsInitError::VcsProcessStdinWriteError(error) => fmt::Display::fmt(error, f),
    VcsInitError::VcsProcessOutputReadError(error) => fmt::Display::fmt(error, f),
    VcsInitError::VcsProcessOutputLimitError(error) => fmt::Display::fmt(error, f),
    VcsInitError::VcsProcessMissingExitCodeError(error) => fmt::Display::fmt(error, f),
    VcsInitError::VcsRepositoryDetectionError(error) => fmt::Display::fmt(error, f),
    VcsInitError::VcsUnsupportedOperationError(error) => fmt::Display::fmt(error, f),
});
error_message!(ReviewGetBranchCommitsError, |this, f| match this {
    ReviewGetBranchCommitsError::VcsCheckpointStorageError(error) => fmt::Display::fmt(error, f),
    ReviewGetBranchCommitsError::VcsProcessSpawnError(error) => fmt::Display::fmt(error, f),
    ReviewGetBranchCommitsError::VcsProcessExitError(error) => fmt::Display::fmt(error, f),
    ReviewGetBranchCommitsError::VcsProcessTimeoutError(error) => fmt::Display::fmt(error, f),
    ReviewGetBranchCommitsError::VcsProcessStdinWriteError(error) => fmt::Display::fmt(error, f),
    ReviewGetBranchCommitsError::VcsProcessOutputReadError(error) => fmt::Display::fmt(error, f),
    ReviewGetBranchCommitsError::VcsProcessOutputLimitError(error) => fmt::Display::fmt(error, f),
    ReviewGetBranchCommitsError::VcsProcessMissingExitCodeError(error) =>
        fmt::Display::fmt(error, f),
    ReviewGetBranchCommitsError::VcsRepositoryDetectionError(error) => fmt::Display::fmt(error, f),
    ReviewGetBranchCommitsError::VcsUnsupportedOperationError(error) => fmt::Display::fmt(error, f),
    ReviewGetBranchCommitsError::GitCommandError(error) => fmt::Display::fmt(error, f),
});
error_message!(TerminalOpenError, |this, f| match this {
    TerminalOpenError::TerminalCwdNotFoundError(error) => fmt::Display::fmt(error, f),
    TerminalOpenError::TerminalCwdNotDirectoryError(error) => fmt::Display::fmt(error, f),
    TerminalOpenError::TerminalCwdStatError(error) => fmt::Display::fmt(error, f),
    TerminalOpenError::TerminalHistoryError(error) => fmt::Display::fmt(error, f),
    TerminalOpenError::TerminalSessionLookupError(error) => fmt::Display::fmt(error, f),
    TerminalOpenError::TerminalProviderInstanceNotFoundError(error) => fmt::Display::fmt(error, f),
    TerminalOpenError::TerminalProviderEnvironmentError(error) => fmt::Display::fmt(error, f),
    TerminalOpenError::TerminalNotRunningError(error) => fmt::Display::fmt(error, f),
    TerminalOpenError::TerminalProcessChangedError(error) => fmt::Display::fmt(error, f),
    TerminalOpenError::TerminalWriteError(error) => fmt::Display::fmt(error, f),
    TerminalOpenError::TerminalResizeError(error) => fmt::Display::fmt(error, f),
});
error_message!(PreviewOpenError, |this, f| match this {
    PreviewOpenError::PreviewSessionLookupError(error) => fmt::Display::fmt(error, f),
    PreviewOpenError::PreviewInvalidUrlError(error) => fmt::Display::fmt(error, f),
    PreviewOpenError::PreviewControlRequiredError(error) => fmt::Display::fmt(error, f),
});
