//! Status as the rest of the server asks for it: the wire shapes, with what only the server
//! knows (settings, pull requests, the pull itself) asked of a [`StatusHost`].

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use serde::ser::{SerializeStruct, Serializer};
use tokio_util::sync::CancellationToken;

use super::exec::{self, Call, trim_ascii};
use super::types::{
    ChangeRequest, ChangeRequestState, FullStatus, LocalOptions, LocalStatus, RemoteDetails,
    RemoteOptions, RemoteStatus, SourceControlProviderInfo,
};
use super::{Cache, Status, cache_path};
use crate::error::GitCommandError;
use crate::paths;
use crate::repo::{Repository, detect_repository};

const RESULT_TTL: Duration = Duration::from_secs(1);
const DETECTION_TTL: Duration = Duration::from_secs(5 * 60);
const CAPACITY: usize = 2_048;

/// Why a status could not be read, in the shape clients receive it.
#[derive(Debug, Clone, thiserror::Error)]
pub enum StatusError {
    #[error(transparent)]
    Git(Box<GitCommandError>),
    #[error("Git manager failed in {operation}: {detail}")]
    Manager {
        operation: String,
        cwd: String,
        detail: String,
    },
}

impl From<GitCommandError> for StatusError {
    fn from(error: GitCommandError) -> Self {
        Self::Git(Box::new(error))
    }
}

impl Serialize for StatusError {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Git(error) => error.serialize(serializer),
            Self::Manager {
                operation,
                cwd,
                detail,
            } => {
                let mut fields = serializer.serialize_struct("GitManagerError", 4)?;
                fields.serialize_field("_tag", "GitManagerError")?;
                fields.serialize_field("operation", operation)?;
                fields.serialize_field("cwd", cwd)?;
                fields.serialize_field("detail", detail)?;
                fields.end()
            }
        }
    }
}

impl StatusError {
    pub(crate) fn manager(operation: &str, cwd: &Path, detail: impl Into<String>) -> Self {
        Self::Manager {
            operation: operation.to_owned(),
            cwd: cwd.to_string_lossy().into_owned(),
            detail: detail.into(),
        }
    }
}

/// How an automatic pull of the default branch ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoPull {
    Pulled,
    CheckoutChanged,
    NotOnDefaultBranch,
    WorkingTreeChanges,
}

/// What the pull request lookup of a remote status needs.
#[derive(Debug, Clone)]
pub struct ChangeRequestLookup<'a> {
    pub branch: &'a str,
    pub upstream_ref: Option<&'a str>,
    pub default_branch: Option<&'a str>,
    pub is_default_branch: bool,
    /// Ask again when the last answer was that there is none.
    pub refresh_missing: bool,
}

/// The pull request of a branch and the commit at its head.
#[derive(Debug, Clone, Default)]
pub struct FoundChangeRequest {
    pub change_request: Option<ChangeRequest>,
    pub head_sha: Option<String>,
}

/// What status needs from the rest of the server.
pub trait StatusHost: Send + Sync + 'static {
    /// Whether anything is watching `cwd` closely enough for a remote poll to be worth it.
    fn should_poll(&self, cwd: &Path) -> impl Future<Output = bool> + Send;

    /// Whether the project that asked for `cwd` pulls its default branch automatically.
    fn auto_pull_enabled(&self, cwd: &Path) -> impl Future<Output = bool> + Send;

    fn source_control_provider(
        &self,
        cwd: &Path,
        branch: Option<&str>,
    ) -> impl Future<Output = Option<SourceControlProviderInfo>> + Send;

    /// A lookup that fails answers the last pull request it knows, or none.
    fn change_request(
        &self,
        cwd: &Path,
        lookup: ChangeRequestLookup<'_>,
    ) -> impl Future<Output = FoundChangeRequest> + Send;

    /// Makes the next [`StatusHost::change_request`] of `cwd` ask the provider again.
    fn invalidate_change_requests(&self, _cwd: &Path) {}

    /// Under the checkout's lease: [`auto_pull_blocker`], then the pull.
    fn auto_pull_default_branch(
        &self,
        cwd: &Path,
        branch: &str,
    ) -> impl Future<Output = Result<AutoPull, StatusError>> + Send;
}

/// Why `cwd` must not be pulled automatically, read again just before pulling.
///
/// # Errors
/// If the status cannot be read.
pub async fn auto_pull_blocker(
    status: &Status,
    cwd: &Path,
    expected_branch: &str,
    cancel: &CancellationToken,
) -> Result<Option<AutoPull>, GitCommandError> {
    let options = LocalOptions {
        without_numstat: true,
        full_stat_check: true,
        ..LocalOptions::default()
    };
    let local = status.local_details(cwd, &options, cancel).await?;
    Ok(
        if !local.is_repo
            || local.branch.as_deref() != Some(expected_branch)
            || !local.has_upstream
            || local.ahead_count > 0
            || local.behind_count == 0
        {
            Some(AutoPull::CheckoutChanged)
        } else if !local.is_default_branch {
            Some(AutoPull::NotOnDefaultBranch)
        } else if local.has_working_tree_changes {
            Some(AutoPull::WorkingTreeChanges)
        } else {
            None
        },
    )
}

#[derive(Debug, Clone, Default)]
pub struct RemoteStatusOptions {
    pub without_refresh: bool,
    pub refresh_missing_change_request: bool,
    /// Details the caller has just read.
    pub details: Option<RemoteDetails>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Divergence {
    pub branch: String,
    pub ahead: u64,
    pub behind: u64,
    pub details: RemoteDetails,
}

#[derive(Debug, Clone)]
struct Detected {
    repository: Repository,
    /// Which directories up to the root held a `.git` when it was detected.
    git_entries: Vec<bool>,
}

fn git_entries(cwd: &Path, root: &Path) -> Vec<bool> {
    let mut entries = Vec::new();
    for directory in cwd.ancestors() {
        entries.push(directory.join(".git").exists());
        if paths::resolve(directory, ".") == paths::resolve(root, ".") {
            break;
        }
    }
    entries
}

struct Caches {
    detected: Cache<PathBuf, Option<Detected>>,
    /// Separate entries, so a read without totals is never served to a caller that shows them.
    local: Cache<(PathBuf, bool), LocalStatus>,
    remote: Cache<PathBuf, Option<RemoteStatus>>,
}

pub struct StatusWorkflow<H> {
    status: Status,
    host: Arc<H>,
    caches: Arc<Caches>,
}

impl<H> Clone for StatusWorkflow<H> {
    fn clone(&self) -> Self {
        Self {
            status: self.status.clone(),
            host: Arc::clone(&self.host),
            caches: Arc::clone(&self.caches),
        }
    }
}

impl<H> std::fmt::Debug for StatusWorkflow<H> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StatusWorkflow").finish_non_exhaustive()
    }
}

impl<H: StatusHost> StatusWorkflow<H> {
    #[must_use]
    pub fn new(status: Status, host: Arc<H>) -> Self {
        Self {
            status,
            host,
            caches: Arc::new(Caches {
                detected: Cache::new(CAPACITY),
                local: Cache::new(CAPACITY),
                remote: Cache::new(CAPACITY),
            }),
        }
    }

    #[must_use]
    pub fn status(&self) -> &Status {
        &self.status
    }

    #[must_use]
    pub fn host(&self) -> &H {
        &self.host
    }

    /// The repository `cwd` is in; one git cannot read counts as none.
    async fn detect(
        &self,
        operation: &str,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<Option<Repository>, StatusError> {
        let key = cwd.to_path_buf();
        let load = async {
            match detect_repository(self.status.git(), cwd, cancel).await {
                Ok(Some(repository)) => Ok(Some(Detected {
                    git_entries: git_entries(cwd, Path::new(&repository.root_path)),
                    repository,
                })),
                Ok(None) => Ok(None),
                Err(crate::error::VcsError::Exit { .. }) => Ok(None),
                Err(_) => Err(StatusError::manager(
                    operation,
                    cwd,
                    "Failed to detect a VCS repository for this Git workflow.",
                )),
            }
        };
        let lifetime = |detected: &Option<Detected>| {
            if detected.is_some() {
                DETECTION_TTL
            } else {
                Duration::ZERO
            }
        };
        let Some(cached) = self
            .caches
            .detected
            .get_or_load(&key, lifetime, load)
            .await?
        else {
            return Ok(None);
        };
        let metadata = cached.repository.metadata_path.as_deref();
        if metadata.is_none_or(|metadata| paths::resolve(cwd, metadata).exists())
            && git_entries(cwd, Path::new(&cached.repository.root_path)) == cached.git_entries
        {
            return Ok(Some(cached.repository));
        }
        self.caches.detected.invalidate(&key);
        Ok(detect_repository(self.status.git(), cwd, cancel)
            .await
            .ok()
            .flatten())
    }

    /// The root of the work tree `cwd` is in.
    ///
    /// # Errors
    /// If detection fails.
    pub async fn repository_root(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<Option<PathBuf>, StatusError> {
        let repository = self
            .detect("GitWorkflowService.repositoryRoot", cwd, cancel)
            .await?;
        Ok(repository.map(|repository| PathBuf::from(repository.root_path)))
    }

    async fn read_local(
        &self,
        cwd: &Path,
        include_branch_changes: bool,
        cancel: &CancellationToken,
    ) -> Result<LocalStatus, StatusError> {
        let options = LocalOptions {
            without_divergence: true,
            include_branch_changes,
            ..LocalOptions::default()
        };
        let details = self.status.local_details(cwd, &options, cancel).await?;
        let provider = if details.has_origin_remote {
            self.host
                .source_control_provider(cwd, details.branch.as_deref())
                .await
        } else {
            None
        };
        Ok(LocalStatus {
            is_repo: details.is_repo,
            source_control_provider: provider,
            has_primary_remote: details.has_origin_remote,
            is_default_ref: details.is_default_branch,
            ref_name: details.branch,
            head_sha: details.head_sha,
            has_working_tree_changes: details.has_working_tree_changes,
            working_tree: details.working_tree,
            branch_changes: details.branch_changes,
        })
    }

    /// The changes of `cwd`, shared by the callers of one second.
    ///
    /// # Errors
    /// If git fails or the index is locked.
    pub async fn local_status(
        &self,
        cwd: &Path,
        include_branch_changes: bool,
        cancel: &CancellationToken,
    ) -> Result<LocalStatus, StatusError> {
        if self
            .detect("GitWorkflowService.localStatus", cwd, cancel)
            .await?
            .is_none()
        {
            return Ok(LocalStatus::default());
        }
        let cwd = paths::real_path(cwd).await;
        self.caches
            .local
            .get_or_load(
                &(cwd.clone(), include_branch_changes),
                |_| RESULT_TTL,
                self.read_local(&cwd, include_branch_changes, cancel),
            )
            .await
    }

    async fn read_remote(
        &self,
        cwd: &Path,
        options: RemoteStatusOptions,
        cancel: &CancellationToken,
    ) -> Result<Option<RemoteStatus>, StatusError> {
        let details = match options.details {
            Some(details) => details,
            None => {
                let remote = RemoteOptions {
                    without_refresh: options.without_refresh,
                    ..RemoteOptions::default()
                };
                self.status.remote_details(cwd, &remote, cancel).await?
            }
        };
        if !details.is_repo {
            return Ok(None);
        }
        let found = match &details.branch {
            Some(branch) if details.has_primary_remote => {
                self.host
                    .change_request(
                        cwd,
                        ChangeRequestLookup {
                            branch,
                            upstream_ref: details.upstream_ref.as_deref(),
                            default_branch: details.default_branch.as_deref(),
                            is_default_branch: details.is_default_branch,
                            refresh_missing: options.refresh_missing_change_request,
                        },
                    )
                    .await
            }
            _ => FoundChangeRequest::default(),
        };
        let shipped = self.shipped_by_merge(cwd, &details, &found, cancel).await;
        Ok(Some(RemoteStatus {
            has_upstream: details.has_upstream,
            // A real upstream delta stays; only the no-upstream fallback counts against the base.
            ahead_count: if shipped && !details.has_upstream {
                0
            } else {
                details.ahead_count
            },
            behind_count: details.behind_count,
            ahead_of_default_count: if shipped {
                0
            } else {
                details.ahead_of_default_count
            },
            pr: found.change_request,
            refs_revision: None,
        }))
    }

    /// Squash and rebase merges land new commits, so HEAD never becomes reachable from the base.
    async fn shipped_by_merge(
        &self,
        cwd: &Path,
        details: &RemoteDetails,
        found: &FoundChangeRequest,
        cancel: &CancellationToken,
    ) -> bool {
        let (Some(change), Some(head)) = (&found.change_request, &found.head_sha) else {
            return false;
        };
        if change.state != ChangeRequestState::Merged {
            return false;
        }
        let default = match &details.default_branch {
            Some(default) => Some(default.clone()),
            None => match self.status.primary_remote(cwd, cancel).await {
                Ok(Some(remote)) => self
                    .status
                    .resolve_default_branch(cwd, &remote, &[], cancel)
                    .await
                    .ok()
                    .flatten(),
                _ => None,
            },
        };
        let into_default = match default {
            Some(default) => change.base_ref == default,
            None => change.base_ref == "main" || change.base_ref == "master",
        };
        into_default
            && Call::new(
                "GitVcsDriver.resolveCommit",
                cwd,
                ["rev-parse", "--verify", "HEAD^{commit}"],
            )
            .stdout(self.status.git(), cancel)
            .await
            .is_ok_and(|commit| commit.trim() == head)
    }

    /// The remote half of the status; `None` outside a repository.
    ///
    /// # Errors
    /// If git fails.
    pub async fn remote_status(
        &self,
        cwd: &Path,
        options: RemoteStatusOptions,
        cancel: &CancellationToken,
    ) -> Result<Option<RemoteStatus>, StatusError> {
        if self
            .detect("GitWorkflowService.remoteStatus", cwd, cancel)
            .await?
            .is_none()
        {
            return Ok(None);
        }
        let cwd = paths::real_path(cwd).await;
        if options.without_refresh || options.refresh_missing_change_request {
            return self.read_remote(&cwd, options, cancel).await;
        }
        self.caches
            .remote
            .get_or_load(
                &cwd.clone(),
                |_| RESULT_TTL,
                self.read_remote(&cwd, options, cancel),
            )
            .await
    }

    /// Both halves at once.
    ///
    /// # Errors
    /// As [`StatusWorkflow::local_status`] and [`StatusWorkflow::remote_status`].
    pub async fn full_status(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<FullStatus, StatusError> {
        let (local, remote) = tokio::try_join!(
            self.local_status(cwd, true, cancel),
            self.remote_status(cwd, RemoteStatusOptions::default(), cancel),
        )?;
        Ok(FullStatus::merge(local, remote))
    }

    pub async fn invalidate_local_status(&self, cwd: &Path) {
        let cwd = paths::real_path(cwd).await;
        self.caches.local.invalidate(&(cwd.clone(), true));
        self.caches.local.invalidate(&(cwd, false));
    }

    pub async fn invalidate_remote_status(&self, cwd: &Path) {
        let cwd = paths::real_path(cwd).await;
        self.caches.remote.invalidate(&cwd);
    }

    /// Everything cached about `cwd`, the pull request included.
    pub async fn invalidate_status(&self, cwd: &Path) {
        self.invalidate_local_status(cwd).await;
        self.invalidate_remote_status(cwd).await;
        self.host.invalidate_change_requests(&cache_path(cwd));
    }

    /// The checked-out branch.
    ///
    /// # Errors
    /// If git cannot say.
    pub async fn current_branch(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<Option<String>, StatusError> {
        const OPERATION: &str = "GitWorkflowService.currentBranch";
        if self.detect(OPERATION, cwd, cancel).await?.is_none() {
            return Ok(None);
        }
        let result = Call::new(OPERATION, cwd, ["symbolic-ref", "--quiet", "HEAD"])
            .allow_failure()
            .timeout(Duration::from_secs(5))
            .run(self.status.git(), cancel)
            .await?;
        match result.exit_code {
            0 => {
                let head = trim_ascii(&result.stdout);
                let branch = head.strip_prefix("refs/heads/").unwrap_or(head);
                Ok((!branch.is_empty()).then(|| branch.to_owned()))
            }
            1 => Ok(None),
            code => Err(GitCommandError {
                operation: OPERATION.to_owned(),
                command: "git symbolic-ref".to_owned(),
                cwd: cwd.to_string_lossy().into_owned(),
                argument_count: Some(3),
                exit_code: Some(code),
                stdout_length: Some(exec::utf16_len(&result.stdout)),
                stderr_length: Some(exec::utf16_len(&result.stderr)),
                detail: "Failed to read the checked-out branch.".to_owned(),
                ..GitCommandError::default()
            }
            .into()),
        }
    }

    /// Ahead and behind of the checked-out branch against its last fetched upstream.
    ///
    /// # Errors
    /// If git fails.
    pub async fn upstream_divergence(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<Option<Divergence>, StatusError> {
        let options = RemoteOptions {
            without_refresh: true,
            ..RemoteOptions::default()
        };
        let details = self.status.remote_details(cwd, &options, cancel).await?;
        Ok(details
            .branch
            .clone()
            .filter(|_| details.has_upstream)
            .map(|branch| Divergence {
                branch,
                ahead: details.ahead_count,
                behind: details.behind_count,
                details,
            }))
    }

    /// The `HEAD` file of `cwd`, which a watcher follows.
    pub async fn head_path(&self, cwd: &Path, cancel: &CancellationToken) -> Option<PathBuf> {
        // Clients keep watching threads whose worktree was removed; spawning there fails.
        if !cwd.try_exists().unwrap_or(true) {
            return None;
        }
        let output = Call::new(
            "GitWorkflowService.headPath",
            cwd,
            ["rev-parse", "--path-format=absolute", "--git-path", "HEAD"],
        )
        .allow_failure()
        .run(self.status.git(), cancel)
        .await
        .ok()?;
        let path = output.stdout.trim();
        (output.exit_code == 0 && !path.is_empty()).then(|| PathBuf::from(path))
    }
}
