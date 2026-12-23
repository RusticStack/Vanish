//! What the errors say to people and agents.

use std::fmt;

use crate::check::js_trim;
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
        SecretRequestFailureReason::FieldsMismatch => "This request asks for different values. Update the app and try again.",
        SecretRequestFailureReason::AgentStopped => "The agent that asked has stopped, so this secret can't be used.",
        SecretRequestFailureReason::StoreFailed => "Could not store the secret.",
        SecretRequestFailureReason::ReferenceUnreadable => "Could not read the secret from the secret provider.",
        SecretRequestFailureReason::RecordFailed => "Saved the secret, but could not update the request.",
        SecretRequestFailureReason::InvalidRef => "That secretRef is not valid.",
        SecretRequestFailureReason::ReadFailed => "Could not read the secret.",
        SecretRequestFailureReason::RefUnavailable => "That secretRef was already used or does not exist. Ask the user again with request_secret.",
        SecretRequestFailureReason::RefExpired => "That secretRef expired. Ask the user again with request_secret.",
        SecretRequestFailureReason::ConsumeFailed => "Could not use that secretRef. Try again.",
        SecretRequestFailureReason::NotAFileRequest => "The user did not save this secret for shell use. Ask again with request_secret and delivery: \"file\".",
    }
}

error_message!(AuthAccessStreamError, |this, f| {
f.write_str(&this.message)
});
error_message!(AuthMcpApprovalError, |this, f| {
f.write_str(&this.message)
});
error_message!(AuthMcpRegistrationError, |this, f| {
f.write_str(&this.error_description)
});
error_message!(AuthMcpTokenError, |this, f| {
f.write_str(&this.error_description)
});
error_message!(EnvironmentAuthorizationError, |this, f| {
f.write_str(&this.message)
});
error_message!(EnvironmentAuthInvalidError, |this, f| {
write!(
            f,
            "The environment rejected this client's credentials ({}).",
            this.credential_failure_reason
                .map_or_else(|| this.reason.as_str(), |reason| reason.as_str())
        )
});
error_message!(EnvironmentRequestInvalidError, |this, f| {
write!(f, "The environment rejected the request ({}).", this.reason)
});
error_message!(EnvironmentScopeRequiredError, |this, f| {
write!(
            f,
            "This request needs the {} scope, which this client does not have.",
            this.required_permission
                .as_deref()
                .unwrap_or_else(|| this.required_scope.as_str())
        )
});
error_message!(EnvironmentOperationForbiddenError, |this, f| {
write!(f, "The environment refused this operation ({}).", this.reason)
});
error_message!(EnvironmentResourceNotFoundError, |this, f| {
write!(f, "The environment could not find what this request named ({}).", this.reason)
});
error_message!(EnvironmentInternalError, |this, f| {
match this.detail.as_deref().map(js_trim) {
            Some(detail) if !detail.is_empty() => f.write_str(detail),
            _ => write!(f, "The environment failed to answer this request ({}).", this.reason),
        }
});
error_message!(EnvironmentHttpForbiddenError, |this, f| {
f.write_str(&this.message)
});
error_message!(EnvironmentHttpInternalServerError, |this, f| {
f.write_str(&this.message)
});
error_message!(EnvironmentHttpUnauthorizedError, |this, f| {
f.write_str(&this.message)
});
error_message!(TerminalCwdNotFoundError, |this, f| {
write!(f, "Terminal folder does not exist: {}. Restore the folder at this path before retrying.", this.cwd)
});
error_message!(TerminalCwdNotDirectoryError, |this, f| {
write!(f, "Terminal cwd is not a directory: {}", this.cwd)
});
error_message!(TerminalCwdStatError, |this, f| {
write!(f, "Failed to access terminal cwd: {}", this.cwd)
});
error_message!(TerminalHistoryError, |this, f| {
write!(f, "Failed to {} terminal history for thread: {}, terminal: {}", this.operation, this.thread_id, this.terminal_id)
});
error_message!(TerminalSessionLookupError, |this, f| {
write!(f, "Unknown terminal thread: {}, terminal: {}", this.thread_id, this.terminal_id)
});
error_message!(TerminalProviderInstanceNotFoundError, |this, f| {
write!(f, "Provider instance is not available: {}", this.provider_instance_id)
});
error_message!(TerminalProviderEnvironmentError, |this, f| {
write!(f, "Could not prepare the terminal environment for provider instance: {}", this.provider_instance_id)
});
error_message!(TerminalNotRunningError, |this, f| {
write!(f, "Terminal is not running for thread: {}, terminal: {}", this.thread_id, this.terminal_id)
});
error_message!(TerminalProcessChangedError, |this, f| {
f.write_str("")
});
error_message!(TerminalWriteError, |this, f| {
write!(f, "Failed to write to terminal for thread: {}, terminal: {}, PID: {}", this.thread_id, this.terminal_id, this.terminal_pid)
});
error_message!(TerminalResizeError, |this, f| {
write!(f, "Failed to resize terminal for thread: {}, terminal: {}, PID: {} to {}x{}", this.thread_id, this.terminal_id, this.terminal_pid, this.cols, this.rows)
});
error_message!(ProviderMcpSignInError, |this, f| {
f.write_str(&this.detail)
});
error_message!(ProviderUploadFeedbackError, |this, f| {
write!(f, "Failed to upload feedback for thread {}.", this.thread_id)
});
error_message!(ProviderSetupError, |this, f| {
f.write_str(&this.detail)
});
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
write!(f, "Unable to parse keybindings config at {}: {}", this.config_path, this.detail)
});
error_message!(ServerNpmReleaseError, |this, f| {
write!(f, "Could not check the configured npm registry: {}", this.reason)
});
error_message!(ServerPrepareTriageError, |this, f| {
f.write_str("Could not write the triage session files.")
});
error_message!(ServerProviderUpdateError, |this, f| {
write!(f, "Provider update failed for {}: {}", this.provider, this.reason)
});
error_message!(ServerSelfUpdateError, |this, f| {
write!(f, "Server update failed: {}", this.reason)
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
error_message!(TextGeneratorError, |this, f| {
f.write_str(&this.detail)
});
error_message!(AgentToolsListError, |this, f| {
f.write_str(&this.message)
});
error_message!(GitCommandError, |this, f| {
write!(f, "Git command failed in {} ({}): {}", this.operation, this.cwd, this.detail)?;
        match this.reason {
            Some(reason) => write!(f, " ({reason})"),
            None => Ok(()),
        }
});
error_message!(GitManagerError, |this, f| {
write!(f, "Git manager failed in {}: {}", this.operation, this.detail)
});
error_message!(GitPullRequestMaterializationError, |this, f| {
write!(f, "Failed to materialize pull request #{} branch {} as {}.", this.pull_request_number, this.head_branch, this.local_branch)
});
error_message!(SourceControlProviderError, |this, f| {
write!(f, "Source control provider {} failed in {}: {}", this.provider, this.operation, this.detail)
});
error_message!(TextGenerationError, |this, f| {
write!(f, "Text generation failed in {}: {}", this.operation, this.detail)
});
error_message!(VcsCheckpointStorageError, |this, f| {
write!(f, "Could not {} checkpoint objects.", this.stage)
});
error_message!(VcsProcessSpawnError, |this, f| {
write!(f, "VCS process failed to spawn in {}: {} ({})", this.operation, this.command, this.cwd)
});
error_message!(VcsProcessExitError, |this, f| {
write!(f, "VCS process failed in {}: {} ({}) exited with {} - {}", this.operation, this.command, this.cwd, this.exit_code, this.detail)
});
error_message!(VcsProcessTimeoutError, |this, f| {
write!(f, "VCS process timed out in {}: {} ({}) after {}ms", this.operation, this.command, this.cwd, this.timeout_ms)
});
error_message!(VcsProcessStdinWriteError, |this, f| {
write!(f, "VCS process failed to write {} bytes to stdin in {}: {} ({})", this.stdin_bytes, this.operation, this.command, this.cwd)
});
error_message!(VcsProcessOutputReadError, |this, f| {
write!(f, "VCS process failed to read {} in {}: {} ({})", this.stream, this.operation, this.command, this.cwd)
});
error_message!(VcsProcessOutputLimitError, |this, f| {
write!(f, "VCS process {} produced {} bytes in {}: {} ({}), exceeding the {} byte limit", this.stream, this.observed_bytes, this.operation, this.command, this.cwd, this.max_bytes)
});
error_message!(VcsProcessMissingExitCodeError, |this, f| {
write!(f, "VCS process completed without an exit code in {}: {} ({})", this.operation, this.command, this.cwd)
});
error_message!(VcsRepositoryDetectionError, |this, f| {
write!(f, "VCS repository detection failed in {}: {} - {}", this.operation, this.cwd, this.detail)
});
error_message!(VcsUnsupportedOperationError, |this, f| {
write!(f, "VCS operation is unsupported for {} in {}: {}", this.kind, this.operation, this.detail)
});
error_message!(SourceControlRepositoryError, |this, f| {
write!(f, "Source control repository operation {} failed for {}: {}", this.operation, this.provider, this.detail)
});
error_message!(SourceControlSignInError, |this, f| {
f.write_str(&this.detail)
});
error_message!(PullRequestOperationError, |this, f| {
write!(f, "Pull request operation {} failed: {}", this.operation, this.detail)
});
error_message!(PullRequestUnavailableError, |this, f| {
match this.reason {
            PullRequestUnavailableReason::CliMissing => f.write_str(
                this.requirement
                    .as_deref()
                    .unwrap_or("The tool this host is read through is not installed or set up."),
            ),
            PullRequestUnavailableReason::CliUnauthenticated => f.write_str(
                this.requirement
                    .as_deref()
                    .unwrap_or("This host has no working credentials."),
            ),
            PullRequestUnavailableReason::ProviderUnsupported => f.write_str(
                "Change requests cannot be browsed for this project's host yet.",
            ),
            PullRequestUnavailableReason::RepositoryWithoutProject => match &this.host {
                Some(host) => write!(
                    f,
                    "No project in T3 Code is on {host}. Add any {host} project to read its change requests."
                ),
                None => write!(
                    f,
                    "{} is not a project in T3 Code. Add it as a project to read its change requests.",
                    this.repository.as_deref().unwrap_or("This repository")
                ),
            },
        }
});
error_message!(IssueOperationError, |this, f| {
write!(f, "Issue operation {} failed: {}", this.operation, this.detail)
});
error_message!(IssueTrackerConnectionError, |this, f| {
write!(f, "{} connection failed: {}", this.tracker, this.detail)
});
error_message!(IssueUnavailableError, |this, f| {
f.write_str(match this.reason {
            IssueUnavailableReason::ToolMissing => "The tool this tracker is read through is not installed or set up.",
            IssueUnavailableReason::Unauthenticated => "This tracker has no working credentials.",
            IssueUnavailableReason::TrackerUnsupported => "Issues cannot be browsed for this project yet.",
        })
});
error_message!(OrchestrationDispatchCommandError, |this, f| {
f.write_str(&this.message)
});
error_message!(OrchestrationGetWorkflowScriptError, |this, f| {
f.write_str(match this.reason {
            OrchestrationGetWorkflowScriptErrorReason::InvalidPath => "Workflow scripts must be absolute .js paths.",
            OrchestrationGetWorkflowScriptErrorReason::RootUnavailable => "Script root unavailable.",
            OrchestrationGetWorkflowScriptErrorReason::NotFound => "Script not found.",
            OrchestrationGetWorkflowScriptErrorReason::OutsideRoot => "Script path is outside the workflow scripts root.",
            OrchestrationGetWorkflowScriptErrorReason::NotJs => "Resolved script is not a .js file.",
            OrchestrationGetWorkflowScriptErrorReason::NotRegularFile => "Script is not a regular file.",
            OrchestrationGetWorkflowScriptErrorReason::ChangedDuringRead => "Script changed between resolution and open.",
            OrchestrationGetWorkflowScriptErrorReason::ReadFailed => "Script read failed.",
        })
});
error_message!(OrchestrationV2CheckpointUnavailableError, |this, f| {
write!(f, "Rollback target {} is unavailable for thread {}.", this.target, this.thread_id)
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
            OrchestrationV2StopWorkflowErrorReason::Unsupported => "This provider cannot stop a workflow.",
            OrchestrationV2StopWorkflowErrorReason::Unavailable => "This workflow has no live provider task.",
            OrchestrationV2StopWorkflowErrorReason::StopFailed => "Failed to stop the workflow.",
        })
});
error_message!(OrchestrationV2ThreadLaunchError, |this, f| {
f.write_str(&this.message)
});
error_message!(OrchestrationWorkflowFileError, |this, f| {
f.write_str(match this.reason {
            OrchestrationWorkflowFileErrorReason::InvalidPath => "Workflow files must be absolute paths with the expected extension.",
            OrchestrationWorkflowFileErrorReason::RootUnavailable => "Workflow file root unavailable.",
            OrchestrationWorkflowFileErrorReason::NotFound => "Workflow file not found.",
            OrchestrationWorkflowFileErrorReason::OutsideRoot => "Path is outside the workflow files root.",
            OrchestrationWorkflowFileErrorReason::WrongExtension => "Resolved file has the wrong extension.",
            OrchestrationWorkflowFileErrorReason::NotRegularFile => "Workflow file is not a regular file.",
            OrchestrationWorkflowFileErrorReason::ChangedDuringRead => "Workflow file changed between resolution and open.",
            OrchestrationWorkflowFileErrorReason::ReadFailed => "Workflow file read failed.",
        })
});
error_message!(OrchestratorMcpFailure, |this, f| {
f.write_str(&this.message)
});
error_message!(PeerLinkError, |this, f| {
f.write_str(&this.message)
});
error_message!(PeerLinkRequestError, |this, f| {
f.write_str(match this.reason {
            PeerLinkRequestFailureReason::LoadFailed => "Could not load the link request.",
            PeerLinkRequestFailureReason::NotFound => "This link request no longer exists.",
            PeerLinkRequestFailureReason::AlreadyAnswered => "This link request was already answered.",
            PeerLinkRequestFailureReason::RecordFailed => "Could not update the link request.",
        })
});
error_message!(PeerLinkThreadReadError, |this, f| {
f.write_str(&this.message)
});
error_message!(ThreadHandoffError, |this, f| {
f.write_str(&this.message)
});
error_message!(OrchestrationSearchThreadsError, |this, f| {
f.write_str(&this.message)
});
error_message!(ExternalLauncherBrowserSpawnError, |this, f| {
write!(f, "Failed to launch browser target '{}' with '{}", this.target, this.command)?;
        for arg in &this.args {
            write!(f, " {arg}")?;
        }
        f.write_str("'")
});
error_message!(ExternalLauncherCommandNotFoundError, |this, f| {
write!(f, "Editor command not found: {}", this.command)
});
error_message!(ExternalLauncherEditorSpawnError, |this, f| {
write!(f, "Failed to launch '{}' in {} with '{}", this.target, this.editor, this.command)?;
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
write!(f, "{} cannot open a path containing line breaks or double quotes", this.editor)
});
error_message!(ExternalLauncherRevealTargetMissingError, |this, f| {
write!(f, "No file or folder exists at {}", this.target)
});
error_message!(ExternalLauncherNoDesktopSessionError, |this, f| {
f.write_str("File Explorer cannot open because the T3 Code server runs outside the Windows desktop session")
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
error_message!(TaskFolderError, |this, f| {
f.write_str(&this.detail)
});
error_message!(WorkspaceFoldersError, |this, f| {
f.write_str(&this.detail)
});
error_message!(FilesystemBrowseError, |this, f| {
f.write_str(&this.message)
});
error_message!(AgentSessionImportProjectChangedError, |this, f| {
write!(f, "Project '{}' changed directories. Scan for projects again before importing history.", this.project_id)
});
error_message!(AgentSessionImportProjectNotFoundError, |this, f| {
write!(f, "Project '{}' does not exist.", this.project_id)
});
error_message!(AgentSessionScanError, |this, f| {
write!(f, "Failed to scan agent sessions during {}.", this.operation)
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
f.write_str("Only media a source control host keeps behind a credential can be fetched with one.")
});
error_message!(AssetSigningKeyLoadError, |this, f| {
f.write_str("Failed to load the asset signing key.")
});
error_message!(AttachmentUploadSigningKeyError, |this, f| {
f.write_str("Failed to load the attachment upload signing key.")
});
error_message!(McpAppRequestError, |this, f| {
f.write_str(match this.reason {
            McpAppRequestErrorReason::NotAnApp => "This tool call has no MCP app.",
            McpAppRequestErrorReason::ProviderUnsupported => "This thread's provider cannot run MCP app requests.",
            McpAppRequestErrorReason::SessionStopped => "The app's thread is not running. Send a message in the thread that created it to use the app again.",
            McpAppRequestErrorReason::ToolNotCallable => "This app cannot call that tool.",
            McpAppRequestErrorReason::UnsupportedContent => "Only text and structured content are supported.",
            McpAppRequestErrorReason::RequestFailed => "The app's MCP server request failed.",
        })
});
error_message!(DeviceActionUnavailableError, |this, f| {
if this.reason == DeviceActionUnavailableErrorReason::HelperMissing {
            write!(
                f,
                "Device {} requires a helper missing from this install. Set up device support again.",
                this.operation
            )
        } else {
            write!(f, "Device {} is not supported on {}.", this.operation, this.platform)
        }
});
error_message!(DeviceBootError, |this, f| {
let explanation = match this.reason {
            DeviceBootErrorReason::DiskSpace => "There is not enough free disk space on its device host.",
            DeviceBootErrorReason::Timeout => "The device did not become ready in time.",
            DeviceBootErrorReason::LaunchFailed => "The simulator or emulator could not start.",
        };
        write!(f, "Device {} failed to boot: {explanation}", this.device_id)?;
        match this.diagnostics.as_deref() {
            Some(diagnostics) if !diagnostics.is_empty() => write!(f, "\n\n{diagnostics}"),
            _ => f.write_str(
                " The device host sent no details. Try again or open another device; if it keeps failing, check the device on that host.",
            ),
        }
});
error_message!(DeviceEasAccountError, |this, f| {
f.write_str(&this.reason)
});
error_message!(DeviceHostUnavailableError, |this, f| {
match &this.host_label {
            Some(label) => f.write_str(label)?,
            None => write!(f, "Device host {}", this.host_id)?,
        }
        write!(f, " is unavailable: {}", this.reason)
});
error_message!(DevicePlatformUnavailableError, |this, f| {
write!(f, "{} devices are unavailable on host {}: {}", this.platform, this.host_id, this.reason)
});
error_message!(DeviceNotFoundError, |this, f| {
write!(f, "Device {} was not found on host {}.", this.device_id, this.host_id)
});
error_message!(DeviceOperationError, |this, f| {
write!(f, "Device {} failed: ", this.operation)?;
        match this.reason {
            DeviceOperationErrorReason::CommandFailed => {
                f.write_str("The device command failed")?;
                if let Some(code) = this.exit_code {
                    write!(f, " (exit code {code})")?;
                }
                f.write_str(".")
            }
            DeviceOperationErrorReason::RequestFailed => f.write_str("Could not communicate with device support. Try refreshing devices."),
            DeviceOperationErrorReason::InvalidPayload => f.write_str("The device request could not be encoded."),
            DeviceOperationErrorReason::SettingsFailed => f.write_str("Could not read or save device settings."),
            DeviceOperationErrorReason::HubRejected => f.write_str("The device hub could not complete the request."),
            DeviceOperationErrorReason::PackageManagerMissing => f.write_str("Device support needs npm, which is not on the T3 server's PATH. Install npm (it comes with Node.js from nodejs.org), restart T3 Code, then retry."),
        }
});
error_message!(DeviceSimlockIdentityError, |this, f| {
f.write_str(&this.reason)
});
error_message!(DeviceToolUnavailableError, |this, f| {
f.write_str(&this.reason)
});
error_message!(PreviewClearProfileError, |this, f| {
f.write_str("The environment could not delete this browser profile's data.")
});
error_message!(PreviewControlRequiredError, |this, f| {
f.write_str("Take control of the server browser and use its viewer controls.")
});
error_message!(PreviewSessionLookupError, |this, f| {
write!(f, "Unknown preview session: thread={}, tab={}", this.thread_id, this.tab_id)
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
            PreviewStopLocalServerErrorReason::SharedGroup => "This server shares a process group with T3 Code, an agent, or a terminal shell, so it can't be stopped on its own.",
            PreviewStopLocalServerErrorReason::Unsupported => "Stopping servers is not supported on this environment's platform.",
            PreviewStopLocalServerErrorReason::SignalFailed => "The server's processes could not be signaled.",
        })
});
error_message!(McpCapabilityUnavailableError, |this, f| {
write!(f, "MCP credential does not grant the {} capability.", this.capability)
});
error_message!(PreviewAutomationClientDisconnectedError, |this, f| {
write!(f, "Preview automation client {} disconnected during {}.", this.client_id, this.operation)
});
error_message!(PreviewAutomationControlInterruptedError, |this, f| {
f.write_str(match this.reason {
            Some(PreviewAutomationControlReason::AgentMismatch) => "This browser tab belongs to another agent session or a human. Open your own tab.",
            Some(PreviewAutomationControlReason::UnclaimedTab) => "This tab has no agent owner. Ask the user to close it in the browser panel.",
            Some(PreviewAutomationControlReason::HumanControl) => "A human controls this browser tab. Wait until they release control.",
            Some(PreviewAutomationControlReason::TabRequired) => "Multiple browser tabs belong to this session. Pass a tabId from preview_open or from the tabs listed by preview_status.",
            Some(PreviewAutomationControlReason::DialogPending) => "A browser dialog is pending. Read preview_status and resolve it with preview_dialog.",
            Some(PreviewAutomationControlReason::TabLimit) => "Too many server browser tabs are open. Close one with t3_preview_close, or reuse a tabId from preview_status tabs.",
            Some(PreviewAutomationControlReason::Closed) => "This browser tab is closed. Call preview_open.",
            Some(PreviewAutomationControlReason::Interrupted) => "Browser control changed. Take a fresh snapshot before trying again.",
            None => {
                return write!(
                    f,
                    "Preview automation {} was interrupted on client {}.",
                    this.operation, this.client_id
                );
            }
        })
});
error_message!(PreviewAutomationRecordingTransferError, |this, f| {
f.write_str("Preview recording could not be saved to the agent environment.")
});
error_message!(PreviewAutomationRecordingDesktopUpdateRequiredError, |this, f| {
f.write_str("Update the desktop app to transfer recordings. The recording remains on the desktop.")
});
error_message!(PreviewAutomationRecordingTooLargeError, |this, f| {
f.write_str("The recording exceeds 50 MiB. Make a shorter recording.")
});
error_message!(PreviewAutomationRecordingDeadlineExpiredError, |this, f| {
f.write_str("The recording transfer deadline expired.")
});
error_message!(PreviewAutomationUnavailableError, |this, f| {
write!(f, "MCP credential does not grant the {} capability: browser preview tools are off for this thread. Do not retry them. To check a page, use a headless browser from the shell, such as Playwright, or curl. The user can turn on \"Agent browser access\" in Settings; it applies when the agent session next starts.", this.capability)
});
error_message!(PreviewAutomationNoAvailableHostError, |this, f| {
write!(f, "No preview automation host is available for {} in environment {}. The server-owned browser may be starting or reconnecting. Retry preview_status, then call preview_open if no tab is available. If it remains unavailable, report the browser connection failure.", this.operation, this.environment_id)
});
error_message!(PreviewAutomationUnsupportedClientError, |this, f| {
write!(f, "Preview automation client {} does not support {}.", this.client_id, this.operation)
});
error_message!(PreviewAutomationTabNotFoundError, |this, f| {
match this.tab_id.as_deref() {
            Some(tab) if !tab.is_empty() => write!(
                f,
                "Preview tab {tab} was not found for {}. Omit tabId to use the current tab, or call preview_open.",
                this.operation
            ),
            _ => write!(
                f,
                "No active preview tab was found for {}. Call preview_open first.",
                this.operation
            ),
        }
});
error_message!(PreviewAutomationTimeoutError, |this, f| {
write!(
            f,
            "Preview automation {} timed out after {}ms.",
            this.operation, this.timeout_ms
        )?;
        if let Some(stages) = this.pending_stages.as_deref().filter(|stages| !stages.is_empty()) {
            f.write_str(" Waiting for: ")?;
            for (index, stage) in stages.iter().enumerate() {
                if index > 0 {
                    f.write_str(", ")?;
                }
                write!(f, "{stage}")?;
            }
            f.write_str(".")?;
        }
        match &this.reason {
            Some(reason) => write!(f, " {reason}"),
            None => Ok(()),
        }
});
error_message!(PreviewAutomationExecutionError, |this, f| {
match &this.reason {
            Some(reason) => write!(f, "Preview automation {} failed: {reason}", this.operation),
            None => write!(
                f,
                "Preview automation {} failed on client {}.",
                this.operation, this.client_id
            ),
        }
});
error_message!(PreviewAutomationInvalidSelectorError, |this, f| {
if this.stale_ref == Some(true) {
            return f.write_str("This element ref is stale. Navigation, dialogs, and new snapshots replace refs; take a fresh snapshot and use its refs.");
        }
        let (Some(kind), Some(length)) = (this.selector_kind, this.selector_length) else {
            return write!(f, "Preview automation {} received an invalid selector.", this.operation);
        };
        let guidance = if kind.as_str() == "locator" {
            "Use aria-ref=<ref> from the latest snapshot or a Playwright role/text selector; put CSS in selector."
        } else {
            "selector takes CSS; use locator for aria-ref=<ref>, role, or text targets."
        };
        write!(
            f,
            "Preview automation {} received an invalid {kind} ({length} characters). {guidance}",
            this.operation
        )
});
error_message!(PreviewAutomationTargetNotEditableError, |this, f| {
let operation = this.operation;
        match (this.selector_kind, this.selector_length) {
            (Some(kind), _) if kind.as_str() == "focused-element" => write!(
                f,
                "Preview automation {operation} requires an editable focused element."
            ),
            (Some(kind), Some(length)) => write!(
                f,
                "Preview automation {operation} requires an editable {kind} ({length} characters)."
            ),
            _ => write!(f, "Preview automation {operation} requires an editable target."),
        }
});
error_message!(PreviewAutomationResultTooLargeError, |this, f| {
match this.maximum_bytes {
            None => write!(
                f,
                "Preview automation {} produced a result that is too large.",
                this.operation
            ),
            Some(maximum) => write!(
                f,
                "Preview automation {} produced a result larger than {maximum} bytes.",
                this.operation
            ),
        }
});
error_message!(PreviewAutomationRequestQueueClosedError, |this, f| {
write!(f, "Preview automation client {} stopped accepting {} requests.", this.client_id, this.operation)
});
error_message!(PreviewAutomationRemoteUnavailableError, |this, f| {
write!(f, "Preview automation {} is unavailable on client {}.", this.operation, this.client_id)
});
error_message!(PreviewAutomationMalformedResponseError, |this, f| {
write!(f, "Preview automation client {} returned a malformed response for {}.", this.client_id, this.operation)
});
error_message!(PreviewCaptureFailure, |this, f| {
match this.reason {
            PreviewCaptureFailureReason::RendererUnavailable => f.write_str("The preview renderer is unavailable. Reopen the preview tab before retrying."),
            PreviewCaptureFailureReason::CaptureUnavailable => f.write_str("The preview capture surface is unavailable. Present the target tab and check that the preview host is unlocked, its display is on and its window is restored before retrying."),
            PreviewCaptureFailureReason::CaptureTimeout => write!(f, "Preview capture timed out during {}. Check the preview host's lock, display and window state before retrying.", this.stage),
            PreviewCaptureFailureReason::RecordingConflict => f.write_str("A recording capture is already starting, stopping or active. Wait for it to settle, or stop the active recording before retrying."),
            PreviewCaptureFailureReason::CaptureFailed => write!(f, "Preview capture failed during {}. Check the preview host and target tab before retrying.", this.stage),
        }
});
error_message!(UsageReadError, |this, f| {
write!(f, "Usage read failed ({}): {}", this.reason, this.detail)
});
error_message!(ScheduledTaskError, |this, f| {
f.write_str(&this.message)
});
error_message!(WorkflowRequestError, |this, f| {
f.write_str(&this.message)
});
error_message!(WorktreeMcpFailure, |this, f| {
f.write_str(&this.message)
});
error_message!(SecretRequestError, |this, f| {
if this.reason == SecretRequestFailureReason::ReferenceUnreadable
            && let Some(provider) = &this.provider
        {
            return write!(f, "Could not read the secret from the secret provider \"{provider}\". Unlock it and try again, or enter the value.");
        }
        f.write_str(secret_request_message(this.reason))
});
error_message!(SettingsSecretUnresolvedError, |this, f| {
write!(f, "Could not read the credential from the secret provider \"{}\". Unlock or fix it in Settings, then try again.", this.provider)
});
error_message!(EnvironmentHttpCommonError, |this, f| match this {
    EnvironmentHttpCommonError::EnvironmentRequestInvalidError(error) => fmt::Display::fmt(error, f),
    EnvironmentHttpCommonError::EnvironmentAuthInvalidError(error) => fmt::Display::fmt(error, f),
    EnvironmentHttpCommonError::EnvironmentScopeRequiredError(error) => fmt::Display::fmt(error, f),
    EnvironmentHttpCommonError::EnvironmentOperationForbiddenError(error) => fmt::Display::fmt(error, f),
    EnvironmentHttpCommonError::EnvironmentResourceNotFoundError(error) => fmt::Display::fmt(error, f),
    EnvironmentHttpCommonError::EnvironmentInternalError(error) => fmt::Display::fmt(error, f),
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
error_message!(GitManagerServiceError, |this, f| match this {
    GitManagerServiceError::GitManagerError(error) => fmt::Display::fmt(error, f),
    GitManagerServiceError::GitPullRequestMaterializationError(error) => fmt::Display::fmt(error, f),
    GitManagerServiceError::GitCommandError(error) => fmt::Display::fmt(error, f),
    GitManagerServiceError::SourceControlProviderError(error) => fmt::Display::fmt(error, f),
    GitManagerServiceError::TextGenerationError(error) => fmt::Display::fmt(error, f),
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
error_message!(ExternalLauncherError, |this, f| match this {
    ExternalLauncherError::ExternalLauncherUnknownEditorError(error) => fmt::Display::fmt(error, f),
    ExternalLauncherError::ExternalLauncherUnsupportedEditorError(error) => fmt::Display::fmt(error, f),
    ExternalLauncherError::ExternalLauncherCommandNotFoundError(error) => fmt::Display::fmt(error, f),
    ExternalLauncherError::ExternalLauncherUnsupportedTargetError(error) => fmt::Display::fmt(error, f),
    ExternalLauncherError::ExternalLauncherRevealTargetMissingError(error) => fmt::Display::fmt(error, f),
    ExternalLauncherError::ExternalLauncherNoDesktopSessionError(error) => fmt::Display::fmt(error, f),
    ExternalLauncherError::ExternalLauncherBrowserSpawnError(error) => fmt::Display::fmt(error, f),
    ExternalLauncherError::ExternalLauncherEditorSpawnError(error) => fmt::Display::fmt(error, f),
});
error_message!(AssetAccessError, |this, f| match this {
    AssetAccessError::AssetWorkspaceContextNotFoundError(error) => fmt::Display::fmt(error, f),
    AssetAccessError::AssetWorkspaceContextResolutionError(error) => fmt::Display::fmt(error, f),
    AssetAccessError::AssetWorkspaceRootNormalizationError(error) => fmt::Display::fmt(error, f),
    AssetAccessError::AssetWorkspacePathValidationError(error) => fmt::Display::fmt(error, f),
    AssetAccessError::AssetPreviewTypeValidationError(error) => fmt::Display::fmt(error, f),
    AssetAccessError::AssetWorkspaceAssetInspectionError(error) => fmt::Display::fmt(error, f),
    AssetAccessError::AssetWorkspaceAssetNotFoundError(error) => fmt::Display::fmt(error, f),
    AssetAccessError::AssetWorkspaceResolutionError(error) => fmt::Display::fmt(error, f),
    AssetAccessError::AssetAttachmentNotFoundError(error) => fmt::Display::fmt(error, f),
    AssetAccessError::AssetProjectFaviconResolutionError(error) => fmt::Display::fmt(error, f),
    AssetAccessError::AssetProjectFaviconInspectionError(error) => fmt::Display::fmt(error, f),
    AssetAccessError::AssetProjectFaviconNotFoundError(error) => fmt::Display::fmt(error, f),
    AssetAccessError::AssetGitHubMediaUrlValidationError(error) => fmt::Display::fmt(error, f),
    AssetAccessError::AssetSigningKeyLoadError(error) => fmt::Display::fmt(error, f),
});
error_message!(ReviewDiffPreviewError, |this, f| match this {
    ReviewDiffPreviewError::VcsError(error) => fmt::Display::fmt(error, f),
    ReviewDiffPreviewError::GitCommandError(error) => fmt::Display::fmt(error, f),
});
error_message!(DeviceError, |this, f| match this {
    DeviceError::DeviceHostUnavailableError(error) => fmt::Display::fmt(error, f),
    DeviceError::DevicePlatformUnavailableError(error) => fmt::Display::fmt(error, f),
    DeviceError::DeviceNotFoundError(error) => fmt::Display::fmt(error, f),
    DeviceError::DeviceBootError(error) => fmt::Display::fmt(error, f),
    DeviceError::DeviceOperationError(error) => fmt::Display::fmt(error, f),
    DeviceError::DeviceActionUnavailableError(error) => fmt::Display::fmt(error, f),
});
error_message!(DeviceToolError, |this, f| match this {
    DeviceToolError::DeviceToolUnavailableError(error) => fmt::Display::fmt(error, f),
    DeviceToolError::DeviceHostUnavailableError(error) => fmt::Display::fmt(error, f),
    DeviceToolError::DevicePlatformUnavailableError(error) => fmt::Display::fmt(error, f),
    DeviceToolError::DeviceNotFoundError(error) => fmt::Display::fmt(error, f),
    DeviceToolError::DeviceBootError(error) => fmt::Display::fmt(error, f),
    DeviceToolError::DeviceOperationError(error) => fmt::Display::fmt(error, f),
    DeviceToolError::DeviceActionUnavailableError(error) => fmt::Display::fmt(error, f),
});
error_message!(PreviewError, |this, f| match this {
    PreviewError::PreviewSessionLookupError(error) => fmt::Display::fmt(error, f),
    PreviewError::PreviewInvalidUrlError(error) => fmt::Display::fmt(error, f),
    PreviewError::PreviewControlRequiredError(error) => fmt::Display::fmt(error, f),
});
error_message!(PreviewAutomationError, |this, f| match this {
    PreviewAutomationError::PreviewAutomationRecordingTransferError(error) => fmt::Display::fmt(error, f),
    PreviewAutomationError::PreviewAutomationRecordingDesktopUpdateRequiredError(error) => fmt::Display::fmt(error, f),
    PreviewAutomationError::PreviewAutomationRecordingTooLargeError(error) => fmt::Display::fmt(error, f),
    PreviewAutomationError::PreviewAutomationRecordingDeadlineExpiredError(error) => fmt::Display::fmt(error, f),
    PreviewAutomationError::PreviewAutomationUnavailableError(error) => fmt::Display::fmt(error, f),
    PreviewAutomationError::PreviewAutomationNoAvailableHostError(error) => fmt::Display::fmt(error, f),
    PreviewAutomationError::PreviewAutomationUnsupportedClientError(error) => fmt::Display::fmt(error, f),
    PreviewAutomationError::PreviewAutomationTabNotFoundError(error) => fmt::Display::fmt(error, f),
    PreviewAutomationError::PreviewAutomationTimeoutError(error) => fmt::Display::fmt(error, f),
    PreviewAutomationError::PreviewAutomationControlInterruptedError(error) => fmt::Display::fmt(error, f),
    PreviewAutomationError::PreviewAutomationExecutionError(error) => fmt::Display::fmt(error, f),
    PreviewAutomationError::PreviewAutomationInvalidSelectorError(error) => fmt::Display::fmt(error, f),
    PreviewAutomationError::PreviewAutomationTargetNotEditableError(error) => fmt::Display::fmt(error, f),
    PreviewAutomationError::PreviewAutomationResultTooLargeError(error) => fmt::Display::fmt(error, f),
    PreviewAutomationError::PreviewAutomationClientDisconnectedError(error) => fmt::Display::fmt(error, f),
    PreviewAutomationError::PreviewAutomationRequestQueueClosedError(error) => fmt::Display::fmt(error, f),
    PreviewAutomationError::PreviewAutomationRemoteUnavailableError(error) => fmt::Display::fmt(error, f),
    PreviewAutomationError::PreviewAutomationMalformedResponseError(error) => fmt::Display::fmt(error, f),
});
error_message!(IssuesListError, |this, f| match this {
    IssuesListError::IssueUnavailableError(error) => fmt::Display::fmt(error, f),
    IssuesListError::IssueOperationError(error) => fmt::Display::fmt(error, f),
    IssuesListError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(ServerGetConfigError, |this, f| match this {
    ServerGetConfigError::KeybindingsConfigParseError(error) => fmt::Display::fmt(error, f),
    ServerGetConfigError::ServerSettingsError(error) => fmt::Display::fmt(error, f),
    ServerGetConfigError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(ServerRefreshProvidersError, |this, f| match this {
    ServerRefreshProvidersError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
    ServerRefreshProvidersError::ProviderSetupError(error) => fmt::Display::fmt(error, f),
});
error_message!(ToolsListError, |this, f| match this {
    ToolsListError::AgentToolsListError(error) => fmt::Display::fmt(error, f),
    ToolsListError::ServerSettingsError(error) => fmt::Display::fmt(error, f),
    ToolsListError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(ServerUpdateProviderError, |this, f| match this {
    ServerUpdateProviderError::ServerProviderUpdateError(error) => fmt::Display::fmt(error, f),
    ServerUpdateProviderError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(ServerUpdateServerError, |this, f| match this {
    ServerUpdateServerError::ServerSelfUpdateError(error) => fmt::Display::fmt(error, f),
    ServerUpdateServerError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(ServerGetNpmReleaseError, |this, f| match this {
    ServerGetNpmReleaseError::ServerNpmReleaseError(error) => fmt::Display::fmt(error, f),
    ServerGetNpmReleaseError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(ServerUpsertKeybindingError, |this, f| match this {
    ServerUpsertKeybindingError::KeybindingsConfigParseError(error) => fmt::Display::fmt(error, f),
    ServerUpsertKeybindingError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(ServerRunStorageCleanupError, |this, f| match this {
    ServerRunStorageCleanupError::ServerSettingsError(error) => fmt::Display::fmt(error, f),
    ServerRunStorageCleanupError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(ServerReclaimDatabaseSpaceError, |this, f| match this {
    ServerReclaimDatabaseSpaceError::DatabaseReclaimError(error) => fmt::Display::fmt(error, f),
    ServerReclaimDatabaseSpaceError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(PeerLinksListError, |this, f| match this {
    PeerLinksListError::PeerLinkError(error) => fmt::Display::fmt(error, f),
    PeerLinksListError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(ThreadHandoffOptionsError, |this, f| match this {
    ThreadHandoffOptionsError::ThreadHandoffError(error) => fmt::Display::fmt(error, f),
    ThreadHandoffOptionsError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(PeerLinksAnswerRequestError, |this, f| match this {
    PeerLinksAnswerRequestError::PeerLinkRequestError(error) => fmt::Display::fmt(error, f),
    PeerLinksAnswerRequestError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(PeerLinksSubscribeThreadError, |this, f| match this {
    PeerLinksSubscribeThreadError::PeerLinkThreadReadError(error) => fmt::Display::fmt(error, f),
    PeerLinksSubscribeThreadError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(ServerListTextGeneratorModelsError, |this, f| match this {
    ServerListTextGeneratorModelsError::TextGeneratorError(error) => fmt::Display::fmt(error, f),
    ServerListTextGeneratorModelsError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(ServerPrepareTriageError2, |this, f| match this {
    ServerPrepareTriageError2::ServerPrepareTriageError(error) => fmt::Display::fmt(error, f),
    ServerPrepareTriageError2::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(ServerGetUsageSummaryError, |this, f| match this {
    ServerGetUsageSummaryError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
    ServerGetUsageSummaryError::UsageReadError(error) => fmt::Display::fmt(error, f),
});
error_message!(WorkflowsGetError, |this, f| match this {
    WorkflowsGetError::WorkflowRequestError(error) => fmt::Display::fmt(error, f),
    WorkflowsGetError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(ScheduledTasksSubscribeError, |this, f| match this {
    ScheduledTasksSubscribeError::ScheduledTaskError(error) => fmt::Display::fmt(error, f),
    ScheduledTasksSubscribeError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(SecretsAnswerRequestError, |this, f| match this {
    SecretsAnswerRequestError::SecretRequestError(error) => fmt::Display::fmt(error, f),
    SecretsAnswerRequestError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(PullRequestsListError, |this, f| match this {
    PullRequestsListError::PullRequestUnavailableError(error) => fmt::Display::fmt(error, f),
    PullRequestsListError::PullRequestOperationError(error) => fmt::Display::fmt(error, f),
    PullRequestsListError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(SourceControlLookupRepositoryError, |this, f| match this {
    SourceControlLookupRepositoryError::SourceControlRepositoryError(error) => fmt::Display::fmt(error, f),
    SourceControlLookupRepositoryError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(SourceControlSignInStartError, |this, f| match this {
    SourceControlSignInStartError::SourceControlSignInError(error) => fmt::Display::fmt(error, f),
    SourceControlSignInStartError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(ProjectCloneStartError, |this, f| match this {
    ProjectCloneStartError::SourceControlRepositoryError(error) => fmt::Display::fmt(error, f),
    ProjectCloneStartError::OrchestrationDispatchCommandError(error) => fmt::Display::fmt(error, f),
    ProjectCloneStartError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(ProjectsListEntriesError, |this, f| match this {
    ProjectsListEntriesError::ProjectListEntriesError(error) => fmt::Display::fmt(error, f),
    ProjectsListEntriesError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(ProjectsReadFileError, |this, f| match this {
    ProjectsReadFileError::ProjectReadFileError(error) => fmt::Display::fmt(error, f),
    ProjectsReadFileError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(ProjectsSearchContentsError, |this, f| match this {
    ProjectsSearchContentsError::ProjectSearchContentsError(error) => fmt::Display::fmt(error, f),
    ProjectsSearchContentsError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(ProjectsSearchEntriesError, |this, f| match this {
    ProjectsSearchEntriesError::ProjectSearchEntriesError(error) => fmt::Display::fmt(error, f),
    ProjectsSearchEntriesError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(ProjectsEnsureScratchError, |this, f| match this {
    ProjectsEnsureScratchError::OrchestrationDispatchCommandError(error) => fmt::Display::fmt(error, f),
    ProjectsEnsureScratchError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(ProjectsWriteFileError, |this, f| match this {
    ProjectsWriteFileError::ProjectWriteFileError(error) => fmt::Display::fmt(error, f),
    ProjectsWriteFileError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(ProjectsMutateError, |this, f| match this {
    ProjectsMutateError::ProjectMutationError(error) => fmt::Display::fmt(error, f),
    ProjectsMutateError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(ShellOpenInEditorError, |this, f| match this {
    ShellOpenInEditorError::ExternalLauncherUnknownEditorError(error) => fmt::Display::fmt(error, f),
    ShellOpenInEditorError::ExternalLauncherUnsupportedEditorError(error) => fmt::Display::fmt(error, f),
    ShellOpenInEditorError::ExternalLauncherCommandNotFoundError(error) => fmt::Display::fmt(error, f),
    ShellOpenInEditorError::ExternalLauncherUnsupportedTargetError(error) => fmt::Display::fmt(error, f),
    ShellOpenInEditorError::ExternalLauncherRevealTargetMissingError(error) => fmt::Display::fmt(error, f),
    ShellOpenInEditorError::ExternalLauncherNoDesktopSessionError(error) => fmt::Display::fmt(error, f),
    ShellOpenInEditorError::ExternalLauncherBrowserSpawnError(error) => fmt::Display::fmt(error, f),
    ShellOpenInEditorError::ExternalLauncherEditorSpawnError(error) => fmt::Display::fmt(error, f),
    ShellOpenInEditorError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(FilesystemBrowseError2, |this, f| match this {
    FilesystemBrowseError2::FilesystemBrowseError(error) => fmt::Display::fmt(error, f),
    FilesystemBrowseError2::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(WorkspaceListFoldersError, |this, f| match this {
    WorkspaceListFoldersError::WorkspaceFoldersError(error) => fmt::Display::fmt(error, f),
    WorkspaceListFoldersError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(WorkspaceTaskFolderError, |this, f| match this {
    WorkspaceTaskFolderError::TaskFolderError(error) => fmt::Display::fmt(error, f),
    WorkspaceTaskFolderError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(AgentSessionsScanError, |this, f| match this {
    AgentSessionsScanError::AgentSessionScanError(error) => fmt::Display::fmt(error, f),
    AgentSessionsScanError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(AgentSessionsImportError, |this, f| match this {
    AgentSessionsImportError::AgentSessionImportProjectChangedError(error) => fmt::Display::fmt(error, f),
    AgentSessionsImportError::AgentSessionImportProjectNotFoundError(error) => fmt::Display::fmt(error, f),
    AgentSessionsImportError::AgentSessionScanError(error) => fmt::Display::fmt(error, f),
    AgentSessionsImportError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(AssetsCreateUrlError, |this, f| match this {
    AssetsCreateUrlError::AssetWorkspaceContextNotFoundError(error) => fmt::Display::fmt(error, f),
    AssetsCreateUrlError::AssetWorkspaceContextResolutionError(error) => fmt::Display::fmt(error, f),
    AssetsCreateUrlError::AssetWorkspaceRootNormalizationError(error) => fmt::Display::fmt(error, f),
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
    AssetsCreateUrlError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(AssetsPersistChatAttachmentsError, |this, f| match this {
    AssetsPersistChatAttachmentsError::PersistChatAttachmentsError(error) => fmt::Display::fmt(error, f),
    AssetsPersistChatAttachmentsError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(AttachmentsCreateUploadUrlError, |this, f| match this {
    AttachmentsCreateUploadUrlError::AttachmentUploadSigningKeyError(error) => fmt::Display::fmt(error, f),
    AttachmentsCreateUploadUrlError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(McpAppsCallToolError, |this, f| match this {
    McpAppsCallToolError::McpAppRequestError(error) => fmt::Display::fmt(error, f),
    McpAppsCallToolError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(ProviderUploadFeedbackError2, |this, f| match this {
    ProviderUploadFeedbackError2::ProviderUploadFeedbackError(error) => fmt::Display::fmt(error, f),
    ProviderUploadFeedbackError2::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(ProviderMcpSignInStartError, |this, f| match this {
    ProviderMcpSignInStartError::ProviderMcpSignInError(error) => fmt::Display::fmt(error, f),
    ProviderMcpSignInStartError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(SubscribeVcsStatusError, |this, f| match this {
    SubscribeVcsStatusError::GitManagerError(error) => fmt::Display::fmt(error, f),
    SubscribeVcsStatusError::GitPullRequestMaterializationError(error) => fmt::Display::fmt(error, f),
    SubscribeVcsStatusError::GitCommandError(error) => fmt::Display::fmt(error, f),
    SubscribeVcsStatusError::SourceControlProviderError(error) => fmt::Display::fmt(error, f),
    SubscribeVcsStatusError::TextGenerationError(error) => fmt::Display::fmt(error, f),
    SubscribeVcsStatusError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(VcsPullError, |this, f| match this {
    VcsPullError::GitCommandError(error) => fmt::Display::fmt(error, f),
    VcsPullError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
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
    VcsInitError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(ReviewGetBranchCommitsError, |this, f| match this {
    ReviewGetBranchCommitsError::VcsCheckpointStorageError(error) => fmt::Display::fmt(error, f),
    ReviewGetBranchCommitsError::VcsProcessSpawnError(error) => fmt::Display::fmt(error, f),
    ReviewGetBranchCommitsError::VcsProcessExitError(error) => fmt::Display::fmt(error, f),
    ReviewGetBranchCommitsError::VcsProcessTimeoutError(error) => fmt::Display::fmt(error, f),
    ReviewGetBranchCommitsError::VcsProcessStdinWriteError(error) => fmt::Display::fmt(error, f),
    ReviewGetBranchCommitsError::VcsProcessOutputReadError(error) => fmt::Display::fmt(error, f),
    ReviewGetBranchCommitsError::VcsProcessOutputLimitError(error) => fmt::Display::fmt(error, f),
    ReviewGetBranchCommitsError::VcsProcessMissingExitCodeError(error) => fmt::Display::fmt(error, f),
    ReviewGetBranchCommitsError::VcsRepositoryDetectionError(error) => fmt::Display::fmt(error, f),
    ReviewGetBranchCommitsError::VcsUnsupportedOperationError(error) => fmt::Display::fmt(error, f),
    ReviewGetBranchCommitsError::GitCommandError(error) => fmt::Display::fmt(error, f),
    ReviewGetBranchCommitsError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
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
    TerminalOpenError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(PreviewOpenError, |this, f| match this {
    PreviewOpenError::PreviewSessionLookupError(error) => fmt::Display::fmt(error, f),
    PreviewOpenError::PreviewInvalidUrlError(error) => fmt::Display::fmt(error, f),
    PreviewOpenError::PreviewControlRequiredError(error) => fmt::Display::fmt(error, f),
    PreviewOpenError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(PreviewClearProfileError2, |this, f| match this {
    PreviewClearProfileError2::PreviewClearProfileError(error) => fmt::Display::fmt(error, f),
    PreviewClearProfileError2::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(PreviewStopLocalServerError2, |this, f| match this {
    PreviewStopLocalServerError2::PreviewStopLocalServerError(error) => fmt::Display::fmt(error, f),
    PreviewStopLocalServerError2::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(DeviceConfigureError, |this, f| match this {
    DeviceConfigureError::DeviceHostUnavailableError(error) => fmt::Display::fmt(error, f),
    DeviceConfigureError::DevicePlatformUnavailableError(error) => fmt::Display::fmt(error, f),
    DeviceConfigureError::DeviceNotFoundError(error) => fmt::Display::fmt(error, f),
    DeviceConfigureError::DeviceBootError(error) => fmt::Display::fmt(error, f),
    DeviceConfigureError::DeviceOperationError(error) => fmt::Display::fmt(error, f),
    DeviceConfigureError::DeviceActionUnavailableError(error) => fmt::Display::fmt(error, f),
    DeviceConfigureError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(DeviceEasAccountError2, |this, f| match this {
    DeviceEasAccountError2::DeviceEasAccountError(error) => fmt::Display::fmt(error, f),
    DeviceEasAccountError2::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(DeviceSimlockIdentityError2, |this, f| match this {
    DeviceSimlockIdentityError2::DeviceSimlockIdentityError(error) => fmt::Display::fmt(error, f),
    DeviceSimlockIdentityError2::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(SubscribeAuthAccessError, |this, f| match this {
    SubscribeAuthAccessError::AuthAccessStreamError(error) => fmt::Display::fmt(error, f),
    SubscribeAuthAccessError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(DispatchCommandError, |this, f| match this {
    DispatchCommandError::OrchestrationV2DispatchCommandError(error) => fmt::Display::fmt(error, f),
    DispatchCommandError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(GetWorkflowScriptError, |this, f| match this {
    GetWorkflowScriptError::OrchestrationGetWorkflowScriptError(error) => fmt::Display::fmt(error, f),
    GetWorkflowScriptError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(GetNativeChildWorkError, |this, f| match this {
    GetNativeChildWorkError::OrchestrationV2GetNativeChildWorkError(error) => fmt::Display::fmt(error, f),
    GetNativeChildWorkError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(StopWorkflowError, |this, f| match this {
    StopWorkflowError::OrchestrationV2StopWorkflowError(error) => fmt::Display::fmt(error, f),
    StopWorkflowError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(ForceStopThreadError, |this, f| match this {
    ForceStopThreadError::OrchestrationV2ForceStopThreadError(error) => fmt::Display::fmt(error, f),
    ForceStopThreadError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(GetTurnItemError, |this, f| match this {
    GetTurnItemError::OrchestrationV2GetThreadProjectionError(error) => fmt::Display::fmt(error, f),
    GetTurnItemError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(GetTurnDiffError, |this, f| match this {
    GetTurnDiffError::OrchestrationGetTurnDiffError(error) => fmt::Display::fmt(error, f),
    GetTurnDiffError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(GetFullThreadDiffError, |this, f| match this {
    GetFullThreadDiffError::OrchestrationGetFullThreadDiffError(error) => fmt::Display::fmt(error, f),
    GetFullThreadDiffError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(SearchThreadsError, |this, f| match this {
    SearchThreadsError::OrchestrationSearchThreadsError(error) => fmt::Display::fmt(error, f),
    SearchThreadsError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(SearchThreadError, |this, f| match this {
    SearchThreadError::OrchestrationV2SearchThreadError(error) => fmt::Display::fmt(error, f),
    SearchThreadError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(GetArchivedShellSnapshotError, |this, f| match this {
    GetArchivedShellSnapshotError::OrchestrationV2GetShellSnapshotError(error) => fmt::Display::fmt(error, f),
    GetArchivedShellSnapshotError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(LaunchThreadError, |this, f| match this {
    LaunchThreadError::OrchestrationV2ThreadLaunchError(error) => fmt::Display::fmt(error, f),
    LaunchThreadError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
error_message!(SubscribeCommandOutputError, |this, f| match this {
    SubscribeCommandOutputError::OrchestrationV2CommandOutputError(error) => fmt::Display::fmt(error, f),
    SubscribeCommandOutputError::EnvironmentAuthorizationError(error) => fmt::Display::fmt(error, f),
});
