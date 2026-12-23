//! Errors as clients see them: the tags and messages match the contracts of the TypeScript server.

use serde::Serialize;

/// Why a `git` or forge process exited with a non-zero status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum FailureKind {
    Authentication,
    RateLimited,
    CommandFailed,
}

/// Which half of publishing a checkpoint's objects failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageStage {
    Isolate,
    Publish,
}

impl std::fmt::Display for StorageStage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Isolate => "isolate",
            Self::Publish => "publish",
        })
    }
}

/// The output stream of a child process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputStream {
    Stdout,
    Stderr,
}

impl std::fmt::Display for OutputStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Stdout => "stdout",
            Self::Stderr => "stderr",
        })
    }
}

/// What every process error names about the command that failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandContext {
    pub operation: &'static str,
    pub command: String,
    pub cwd: String,
    pub argument_count: usize,
}

/// A failed version control operation.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum VcsError {
    #[error("VCS process failed to spawn in {}: {} ({})", .context.operation, .context.command, .context.cwd)]
    Spawn {
        context: CommandContext,
        #[source]
        source: std::io::Error,
    },
    #[error(
        "VCS process failed in {}: {} ({}) exited with {exit_code} - {detail}",
        .context.operation, .context.command, .context.cwd
    )]
    Exit {
        context: CommandContext,
        exit_code: i32,
        detail: String,
        failure_kind: Option<FailureKind>,
        retryable: bool,
    },
    #[error(
        "VCS process timed out in {}: {} ({}) after {timeout_ms}ms",
        .context.operation, .context.command, .context.cwd
    )]
    Timeout {
        context: CommandContext,
        timeout_ms: u64,
    },
    #[error(
        "VCS process failed to read {stream} in {}: {} ({})",
        .context.operation, .context.command, .context.cwd
    )]
    OutputRead {
        context: CommandContext,
        stream: OutputStream,
        #[source]
        source: std::io::Error,
    },
    #[error(
        "VCS process {stream} produced {observed_bytes} bytes in {}: {} ({}), exceeding the {max_bytes} byte limit",
        .context.operation, .context.command, .context.cwd
    )]
    OutputLimit {
        context: CommandContext,
        stream: OutputStream,
        max_bytes: usize,
        observed_bytes: usize,
    },
    #[error(
        "VCS process completed without an exit code in {}: {} ({})",
        .context.operation, .context.command, .context.cwd
    )]
    MissingExitCode { context: CommandContext },
    #[error("VCS repository detection failed in {operation}: {cwd} - {detail}")]
    RepositoryDetection {
        operation: &'static str,
        cwd: String,
        detail: String,
    },
    #[error("VCS operation is unsupported for git in {operation}: {detail}")]
    Unsupported {
        operation: &'static str,
        detail: String,
    },
    #[error("Could not {stage} checkpoint objects.")]
    CheckpointStorage {
        operation: &'static str,
        cwd: String,
        stage: StorageStage,
        #[source]
        source: std::io::Error,
    },
    /// The caller stopped waiting; the child was told to stop.
    #[error("VCS operation was cancelled")]
    Cancelled,
}

impl VcsError {
    /// The `_tag` the TypeScript contracts give this error.
    #[must_use]
    pub fn tag(&self) -> &'static str {
        match self {
            Self::Spawn { .. } => "VcsProcessSpawnError",
            Self::Exit { .. } => "VcsProcessExitError",
            Self::Timeout { .. } => "VcsProcessTimeoutError",
            Self::OutputRead { .. } => "VcsProcessOutputReadError",
            Self::OutputLimit { .. } => "VcsProcessOutputLimitError",
            Self::MissingExitCode { .. } => "VcsProcessMissingExitCodeError",
            Self::RepositoryDetection { .. } => "VcsRepositoryDetectionError",
            Self::Unsupported { .. } => "VcsUnsupportedOperationError",
            Self::CheckpointStorage { .. } => "VcsCheckpointStorageError",
            Self::Cancelled => "Interrupted",
        }
    }

    /// The short explanation, without the command it happened in.
    #[must_use]
    pub fn detail(&self) -> String {
        match self {
            Self::Exit { detail, .. }
            | Self::RepositoryDetection { detail, .. }
            | Self::Unsupported { detail, .. } => detail.clone(),
            other => other.to_string(),
        }
    }

    /// A `git` failure with an explanation of its own, as when Git answered nonsense.
    pub(crate) fn exit(
        operation: &'static str,
        command: &str,
        cwd: &std::path::Path,
        exit_code: i32,
        detail: impl Into<String>,
    ) -> Self {
        Self::Exit {
            context: CommandContext {
                operation,
                command: command.to_owned(),
                cwd: cwd.to_string_lossy().into_owned(),
                argument_count: 0,
            },
            exit_code,
            detail: detail.into(),
            failure_kind: None,
            retryable: false,
        }
    }
}

/// Fixed reasons a Git command failed; stderr itself can echo credentials and never travels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GitFailureReason {
    AuthenticationFailed,
    BranchAlreadyExists,
    BranchCheckedOutInWorktree,
    ConfigLocked,
    HostKeyUnverified,
    NotARepository,
    PathAlreadyExists,
    PushHookFailed,
    PushRejectedByRemote,
    PushRejectedNonFastForward,
    RefNameConflict,
    RefNotFound,
    RemoteUnreachable,
    TagWouldBeClobbered,
}

impl GitFailureReason {
    /// The wire spelling.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AuthenticationFailed => "authentication_failed",
            Self::BranchAlreadyExists => "branch_already_exists",
            Self::BranchCheckedOutInWorktree => "branch_checked_out_in_worktree",
            Self::ConfigLocked => "config_locked",
            Self::HostKeyUnverified => "host_key_unverified",
            Self::NotARepository => "not_a_repository",
            Self::PathAlreadyExists => "path_already_exists",
            Self::PushHookFailed => "push_hook_failed",
            Self::PushRejectedByRemote => "push_rejected_by_remote",
            Self::PushRejectedNonFastForward => "push_rejected_non_fast_forward",
            Self::RefNameConflict => "ref_name_conflict",
            Self::RefNotFound => "ref_not_found",
            Self::RemoteUnreachable => "remote_unreachable",
            Self::TagWouldBeClobbered => "tag_would_be_clobbered",
        }
    }
}

/// The error of the git operations behind the client's git commands (`GitCommandError`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, thiserror::Error)]
#[serde(rename_all = "camelCase", tag = "_tag", rename = "GitCommandError")]
#[error(
    "Git command failed in {operation} ({cwd}): {detail}{}",
    .reason.map(|reason| format!(" ({})", reason.as_str())).unwrap_or_default()
)]
pub struct GitCommandError {
    pub operation: String,
    pub command: String,
    pub cwd: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub argument_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stdout_length: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stderr_length: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_length: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<GitFailureReason>,
    pub detail: String,
}

impl GitCommandError {
    /// An error carrying only the operation, directory and explanation.
    #[must_use]
    pub fn new(operation: &str, cwd: &std::path::Path, detail: impl Into<String>) -> Self {
        Self {
            operation: operation.to_owned(),
            command: "git".to_owned(),
            cwd: cwd.to_string_lossy().into_owned(),
            detail: detail.into(),
            ..Self::default()
        }
    }
}
