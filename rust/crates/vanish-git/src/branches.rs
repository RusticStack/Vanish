//! Branch names, the branch each one is compared against, and the operations that create, switch,
//! rename and delete them.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::driver::{Cmd, GitDriver, Result, classify_git_failure, is_match, pattern, trim_ascii};
use crate::error::GitCommandError;
use crate::refs::{
    RemoteRef, default_branch_from_head_ref, parse_remote_names, parse_remote_names_in_git_order,
    parse_remote_ref,
};
use crate::repo;

const REF_TIMEOUT: Duration = Duration::from_secs(5);
const BRANCH_TIMEOUT: Duration = Duration::from_secs(10);
const BRANCH_LIST_MAX_OUTPUT_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateRefInput {
    pub cwd: PathBuf,
    pub ref_name: String,
    #[serde(default)]
    pub switch_ref: bool,
    #[serde(default)]
    pub start_point: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateRefResult {
    pub ref_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwitchRefInput {
    pub cwd: PathBuf,
    pub ref_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SwitchRefResult {
    /// `None` on a detached HEAD.
    pub ref_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenameBranchInput {
    pub cwd: PathBuf,
    pub old_branch: String,
    pub new_branch: String,
    /// Fails when the name is taken instead of adding a number to it.
    #[serde(default)]
    pub exact_name: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RenameBranchResult {
    pub branch: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteBranchInput {
    pub cwd: PathBuf,
    pub ref_name: String,
    /// Deletes a branch that is not merged.
    #[serde(default)]
    pub force: bool,
}

/// What a branch is compared against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchBase {
    /// The full ref.
    pub base_ref: String,
    pub branch_name: String,
}

/// The remote branch the current branch follows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Upstream {
    pub upstream_ref: String,
    pub remote_name: String,
    pub branch_name: String,
}

/// The checkout facts that decide whether a default branch may be pulled unasked.
#[derive(Debug, Clone, Copy)]
pub struct AutoPullState<'a> {
    pub is_repo: bool,
    pub branch: Option<&'a str>,
    pub has_upstream: bool,
    pub ahead_count: u64,
    pub behind_count: u64,
    pub is_default_branch: bool,
    pub has_working_tree_changes: bool,
}

/// Why a default branch was left alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum AutoPullBlocker {
    CheckoutChanged,
    NotOnDefaultBranch,
    WorkingTreeChanges,
}

#[must_use]
pub fn auto_pull_blocker(
    state: &AutoPullState<'_>,
    expected_branch: &str,
) -> Option<AutoPullBlocker> {
    if !state.is_repo
        || state.branch != Some(expected_branch)
        || !state.has_upstream
        || state.ahead_count > 0
        || state.behind_count == 0
    {
        Some(AutoPullBlocker::CheckoutChanged)
    } else if !state.is_default_branch {
        Some(AutoPullBlocker::NotOnDefaultBranch)
    } else if state.has_working_tree_changes {
        Some(AutoPullBlocker::WorkingTreeChanges)
    } else {
        None
    }
}

/// The name a push publishes to; only the destination remote's prefix is dropped.
#[must_use]
pub fn publish_branch_name(branch: &str, remote: &str) -> String {
    parse_remote_ref(branch, &[remote])
        .map_or_else(|| branch.to_owned(), |parsed| parsed.branch_name)
}

/// Rejects a name Git would read as an option. A lone "-" means the previous checkout.
pub(crate) fn refuse_option_like(operation: &'static str, cwd: &Path, name: &str) -> Result<()> {
    if name != "-" && name.starts_with('-') {
        let error = GitCommandError {
            command: "git".to_owned(),
            ..GitCommandError::new(operation, cwd, "Ref names cannot start with '-'.")
        };
        return Err(error.into());
    }
    Ok(())
}

pattern!(
    LOCAL_CHANGES_OVERWRITTEN,
    r"(?m)^error: Your local changes to the following files would be overwritten by checkout:"
);

fn checkout_failure_detail(stderr: &str) -> &'static str {
    if is_match(&LOCAL_CHANGES_OVERWRITTEN, stderr) {
        "Your local changes would be overwritten by switching branches. Commit, stash, or discard them, then switch again."
    } else {
        "git checkout failed"
    }
}

impl GitDriver {
    /// The branch `remote`'s HEAD names, if the remote still has it.
    ///
    /// # Errors
    /// If git cannot run.
    pub async fn resolve_default_branch_name(
        &self,
        cwd: &Path,
        remote: &str,
        cancel: &CancellationToken,
    ) -> Result<Option<String>> {
        self.default_branch_name_in(cwd, remote, None, cancel).await
    }

    pub(crate) async fn default_branch_name_in(
        &self,
        cwd: &Path,
        remote: &str,
        git_dir: Option<&Path>,
        cancel: &CancellationToken,
    ) -> Result<Option<String>> {
        // Unlike `symbolic-ref`, this fails when the remote deleted the branch HEAD points at.
        let head = format!("refs/remotes/{remote}/HEAD");
        let mut args = git_dir_args(git_dir);
        args.extend(
            [
                "rev-parse",
                "--verify",
                "--quiet",
                "--symbolic-full-name",
                &head,
            ]
            .map(Into::into),
        );
        let cmd = Cmd::new("GitVcsDriver.resolveDefaultBranchName", cwd, args).allow_failure();
        let output = self.exec(cmd, cancel).await?;
        Ok((output.exit_code == 0)
            .then(|| default_branch_from_head_ref(&output.stdout, remote))
            .flatten())
    }

    /// The default branch of origin, or of the first remote when there is no origin.
    ///
    /// # Errors
    /// If git cannot run.
    pub async fn resolve_primary_default_branch_name(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<Option<String>> {
        if let Some(name) = self
            .resolve_default_branch_name(cwd, "origin", cancel)
            .await?
        {
            return Ok(Some(name));
        }
        let remotes = self.list_remote_names(cwd, cancel).await?;
        match remotes.first() {
            Some(first) if !remotes.iter().any(|name| name == "origin") => {
                self.resolve_default_branch_name(cwd, first, cancel).await
            }
            _ => Ok(None),
        }
    }

    /// The remote names in Git's order.
    ///
    /// # Errors
    /// If git cannot list them.
    pub async fn list_remote_names(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<Vec<String>> {
        let cmd = Cmd::new("GitVcsDriver.listRemoteNames", cwd, ["remote"]);
        Ok(parse_remote_names_in_git_order(
            &self.stdout(cmd, cancel).await?,
        ))
    }

    /// # Errors
    /// If git cannot run.
    pub async fn remote_exists(
        &self,
        cwd: &Path,
        remote: &str,
        cancel: &CancellationToken,
    ) -> Result<bool> {
        let cmd = Cmd::new(
            "GitVcsDriver.remoteExists",
            cwd,
            ["remote", "get-url", "--", remote],
        );
        self.succeeds(cmd, cancel).await
    }

    /// # Errors
    /// If git cannot run.
    pub async fn remote_branch_exists(
        &self,
        cwd: &Path,
        remote: &str,
        branch: &str,
        cancel: &CancellationToken,
    ) -> Result<bool> {
        let cmd = Cmd::new(
            "GitVcsDriver.remoteBranchExists",
            cwd,
            [
                "show-ref",
                "--verify",
                "--quiet",
                &format!("refs/remotes/{remote}/{branch}"),
            ],
        );
        self.succeeds(cmd, cancel).await
    }

    /// Origin, else the first remote; `None` without any.
    ///
    /// # Errors
    /// If git cannot run.
    pub async fn find_primary_remote_name(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<Option<String>> {
        let remotes = self.list_remote_names(cwd, cancel).await?;
        if remotes.is_empty() {
            return Ok(None);
        }
        if self.remote_exists(cwd, "origin", cancel).await? {
            return Ok(Some("origin".to_owned()));
        }
        Ok(remotes.into_iter().next())
    }

    /// As [`Self::find_primary_remote_name`], for work that needs one.
    ///
    /// # Errors
    /// If the repository has no remote.
    pub async fn resolve_primary_remote_name(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<String> {
        match self.find_primary_remote_name(cwd, cancel).await? {
            Some(name) => Ok(name),
            None => Err(
                Cmd::new("GitVcsDriver.resolvePrimaryRemoteName", cwd, ["remote"])
                    .error("No git remote is configured for this repository.")
                    .into(),
            ),
        }
    }

    /// The push remote the config names for this branch.
    ///
    /// # Errors
    /// If git cannot run.
    pub async fn resolve_configured_push_remote_name(
        &self,
        cwd: &Path,
        branch: &str,
        cancel: &CancellationToken,
    ) -> Result<Option<String>> {
        let per_branch = format!("branch.{branch}.pushRemote");
        for key in [per_branch.as_str(), "remote.pushDefault"] {
            if let Some(remote) = self.read_config_value(cwd, key, cancel).await? {
                return Ok(Some(remote));
            }
        }
        Ok(None)
    }

    /// Where a push of `branch` goes: the configured remote, `fallback`, then the primary one.
    ///
    /// # Errors
    /// If git cannot read the config.
    pub async fn resolve_push_remote_name(
        &self,
        cwd: &Path,
        branch: &str,
        fallback: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<Option<String>> {
        if let Some(remote) = self
            .resolve_configured_push_remote_name(cwd, branch, cancel)
            .await?
        {
            return Ok(Some(remote));
        }
        if let Some(remote) = fallback.filter(|remote| !remote.is_empty()) {
            return Ok(Some(remote.to_owned()));
        }
        Ok(self
            .find_primary_remote_name(cwd, cancel)
            .await
            .unwrap_or(None))
    }

    async fn is_ancestor(
        &self,
        cwd: &Path,
        ancestor: &str,
        descendant: &str,
        cancel: &CancellationToken,
    ) -> Result<bool> {
        let cmd = Cmd::new(
            "GitVcsDriver.resolvePublishedBranchRef.isAncestor",
            cwd,
            ["merge-base", "--is-ancestor", ancestor, descendant],
        );
        self.succeeds(cmd, cancel).await
    }

    /// The remote-tracking ref a branch was published to, newest first. Deleting a branch drops
    /// its `pushRemote`, so every remote is checked under both names a push can publish.
    ///
    /// # Errors
    /// If git cannot list remotes or read commits.
    pub async fn resolve_published_branch_ref(
        &self,
        cwd: &Path,
        branch: &str,
        cancel: &CancellationToken,
    ) -> Result<Option<String>> {
        let push = self
            .resolve_configured_push_remote_name(cwd, branch, cancel)
            .await
            .unwrap_or(None);
        let primary = self
            .find_primary_remote_name(cwd, cancel)
            .await
            .unwrap_or(None);
        let remotes = self.list_remote_names(cwd, cancel).await?;
        let mut candidates: Vec<String> = Vec::new();
        for remote in push.iter().chain(&primary).chain(&remotes) {
            if !remotes.contains(remote) {
                continue;
            }
            for name in [branch.to_owned(), publish_branch_name(branch, remote)] {
                let candidate = format!("refs/remotes/{remote}/{name}");
                if !candidates.contains(&candidate) {
                    candidates.push(candidate);
                }
            }
        }
        let mut published: Option<String> = None;
        for candidate in candidates {
            let commit = format!("{candidate}^{{commit}}");
            let cmd = Cmd::new(
                "GitVcsDriver.resolvePublishedBranchRef.hasCommit",
                cwd,
                ["rev-parse", "--verify", "--quiet", &commit],
            );
            if !self.succeeds(cmd, cancel).await? {
                continue;
            }
            let newer = match &published {
                None => true,
                Some(current) => {
                    !self.is_ancestor(cwd, &candidate, current, cancel).await?
                        && self.is_ancestor(cwd, current, &candidate, cancel).await?
                }
            };
            if newer {
                published = Some(candidate);
            }
        }
        Ok(published)
    }

    /// The current branch's upstream on a remote, or on another local branch.
    ///
    /// # Errors
    /// If git cannot run.
    pub async fn resolve_current_upstream(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<Option<Upstream>> {
        let spec = "@{upstream}";
        let cmd = Cmd::new(
            "GitVcsDriver.resolveCurrentUpstream",
            cwd,
            ["rev-parse", "--symbolic-full-name", spec],
        )
        .allow_failure();
        let stdout = self.stdout(cmd, cancel).await?;
        let Some(upstream_ref) = parse_upstream_ref(&stdout, spec) else {
            return Ok(None);
        };
        let remotes = Cmd::new("GitVcsDriver.listRemoteNames", cwd, ["remote"]);
        let remotes = match self.stdout(remotes, cancel).await {
            Ok(stdout) => parse_remote_names(&stdout),
            Err(_) => Vec::new(),
        };
        let parsed = parse_remote_ref(&upstream_ref, &remotes).or_else(|| {
            let (remote, branch) = upstream_ref.split_once('/')?;
            (!remote.is_empty() && !branch.is_empty()).then(|| RemoteRef {
                remote_ref: upstream_ref.clone(),
                remote_name: remote.to_owned(),
                branch_name: branch.to_owned(),
            })
        });
        Ok(parsed.map(|parsed| Upstream {
            upstream_ref,
            remote_name: parsed.remote_name,
            branch_name: parsed.branch_name,
        }))
    }

    /// # Errors
    /// If `revision` names no commit.
    pub async fn resolve_commit(
        &self,
        cwd: &Path,
        revision: &str,
        cancel: &CancellationToken,
    ) -> Result<String> {
        let commit = format!("{revision}^{{commit}}");
        let cmd = Cmd::new(
            "GitVcsDriver.resolveCommit",
            cwd,
            ["rev-parse", "--verify", &commit],
        );
        Ok(self.stdout(cmd, cancel).await?.trim().to_owned())
    }

    /// Git refuses, or resolves to nothing, a name that a branch and a tag share.
    async fn qualify_branch_name(
        &self,
        cwd: &Path,
        name: &str,
        cancel: &CancellationToken,
    ) -> Result<String> {
        Ok(
            if !name.starts_with("refs/") && self.branch_exists(cwd, name, cancel).await? {
                format!("refs/heads/{name}")
            } else {
                name.to_owned()
            },
        )
    }

    /// Creates `branch` at `start_point`, following it when it is a remote branch.
    ///
    /// # Errors
    /// If git cannot create the branch.
    pub async fn create_branch(
        &self,
        cwd: &Path,
        branch: &str,
        start_point: &str,
        cancel: &CancellationToken,
    ) -> Result<()> {
        refuse_option_like("GitVcsDriver.createBranch", cwd, start_point)?;
        let operations = BranchOperations {
            create: "GitVcsDriver.createBranch",
            resolve: "GitVcsDriver.createBranch.resolveStartPoint",
            track: "GitVcsDriver.createBranch.track",
        };
        let result = self
            .create_branch_at(
                &operations,
                cwd,
                branch,
                start_point,
                "git branch create failed",
                cancel,
            )
            .await;
        self.invalidate_after(cwd).await;
        result
    }

    pub(crate) async fn create_branch_at(
        &self,
        operations: &BranchOperations,
        cwd: &Path,
        branch: &str,
        start_point: &str,
        fallback: &str,
        cancel: &CancellationToken,
    ) -> Result<()> {
        // `git branch` does not read a lone - as the previous checkout.
        let start = if start_point == "-" {
            "@{-1}".to_owned()
        } else {
            self.qualify_branch_name(cwd, start_point, cancel).await?
        };
        let create = Cmd::new(
            operations.create,
            cwd,
            ["branch", "--no-track", "--", branch, &start],
        )
        .fallback(fallback);
        self.exec(create, cancel).await?;
        let resolve = Cmd::new(
            operations.resolve,
            cwd,
            ["rev-parse", "--symbolic-full-name", &start],
        )
        .allow_failure();
        let resolved = self.exec(resolve, cancel).await?;
        let start_ref = trim_ascii(&resolved.stdout);
        if resolved.exit_code != 0 || !start_ref.starts_with("refs/remotes/") {
            return Ok(());
        }
        // `git branch` would record a remote start point's upstream itself and fail outright if
        // the config is locked, so tracking is a second write that retries.
        let track = Cmd::new(
            operations.track,
            cwd,
            [
                "branch",
                &format!("--set-upstream-to={start_ref}"),
                "--",
                branch,
            ],
        )
        .writes_shared_config();
        if let Err(error) = self.exec_retrying_config_lock(track, cancel).await {
            tracing::warn!(%error, "created the branch without tracking its start point");
        }
        Ok(())
    }

    /// The branch `branch`'s work is meant to be merged into, as recorded in the config.
    ///
    /// # Errors
    /// If git cannot read the config.
    pub async fn read_branch_base(
        &self,
        cwd: &Path,
        branch: &str,
        cancel: &CancellationToken,
    ) -> Result<Option<String>> {
        let key = format!("branch.{branch}.vanish-merge-base");
        if let Some(base) = self.read_config_value(cwd, &key, cancel).await? {
            return Ok(Some(base));
        }
        let legacy = format!("branch.{branch}.gh-merge-base");
        self.read_config_value(cwd, &legacy, cancel).await
    }

    /// The ref and branch name a base given by any of its spellings means.
    ///
    /// # Errors
    /// If git cannot run.
    pub async fn resolve_branch_base(
        &self,
        cwd: &Path,
        name: &str,
        cancel: &CancellationToken,
    ) -> Result<Option<BranchBase>> {
        let qualified = self.qualify_branch_name(cwd, name, cancel).await?;
        let cmd = Cmd::new(
            "GitVcsDriver.resolveBranchName.resolveRef",
            cwd,
            [
                "rev-parse",
                "--symbolic-full-name",
                "--verify",
                "--end-of-options",
                &qualified,
            ],
        )
        .allow_failure();
        let output = self.exec(cmd, cancel).await?;
        if output.exit_code != 0 {
            if crate::driver::is_non_repository_stderr(&output.stderr)
                || name == "HEAD"
                || name == "@"
                || name.starts_with("refs/")
            {
                return Ok(None);
            }
            let remote = self
                .find_primary_remote_name(cwd, cancel)
                .await
                .unwrap_or(None);
            return Ok(match remote {
                Some(remote)
                    if self
                        .remote_branch_exists(cwd, &remote, name, cancel)
                        .await? =>
                {
                    Some(BranchBase {
                        base_ref: format!("refs/remotes/{remote}/{name}"),
                        branch_name: name.to_owned(),
                    })
                }
                _ => None,
            });
        }
        let full = trim_ascii(&output.stdout).to_owned();
        if let Some(branch) = full.strip_prefix("refs/heads/") {
            let branch_name = branch.to_owned();
            return Ok(Some(BranchBase {
                base_ref: full,
                branch_name,
            }));
        }
        let Some(remote_ref) = full.strip_prefix("refs/remotes/") else {
            return Ok(None);
        };
        let remotes = self.list_remote_names(cwd, cancel).await?;
        let remotes = parse_remote_names(&remotes.join("\n"));
        Ok(
            parse_remote_ref(remote_ref, &remotes).map(|parsed| BranchBase {
                base_ref: full.clone(),
                branch_name: parsed.branch_name,
            }),
        )
    }

    /// Creates a branch, and switches to it when asked.
    ///
    /// # Errors
    /// If git cannot create or check out the branch.
    pub async fn create_ref(
        &self,
        input: &CreateRefInput,
        cancel: &CancellationToken,
    ) -> Result<CreateRefResult> {
        let result = self.create_ref_unchecked(input, cancel).await;
        self.invalidate_after(&input.cwd).await;
        result
    }

    async fn create_ref_unchecked(
        &self,
        input: &CreateRefInput,
        cancel: &CancellationToken,
    ) -> Result<CreateRefResult> {
        let mut args = vec!["branch", "--", &input.ref_name];
        args.extend(
            input
                .start_point
                .as_deref()
                .filter(|start| !start.is_empty()),
        );
        // `branch.autoSetupMerge=always` records the starting branch as the upstream.
        let cmd = Cmd::new("GitVcsDriver.createRef", &input.cwd, args)
            .timeout(BRANCH_TIMEOUT)
            .fallback("git branch create failed")
            .writes_shared_config();
        self.exec(cmd, cancel).await?;
        if input.switch_ref {
            let switch = SwitchRefInput {
                cwd: input.cwd.clone(),
                ref_name: input.ref_name.clone(),
            };
            self.switch_ref(&switch, cancel).await?;
        }
        Ok(CreateRefResult {
            ref_name: input.ref_name.clone(),
        })
    }

    /// Checks out a local branch, or a remote branch through a local branch that follows it.
    ///
    /// # Errors
    /// If git refuses the checkout, for one because local changes would be lost.
    pub async fn switch_ref(
        &self,
        input: &SwitchRefInput,
        cancel: &CancellationToken,
    ) -> Result<SwitchRefResult> {
        let result = self.switch_ref_unchecked(input, cancel).await;
        self.invalidate_after(&input.cwd).await;
        result
    }

    async fn switch_ref_unchecked(
        &self,
        input: &SwitchRefInput,
        cancel: &CancellationToken,
    ) -> Result<SwitchRefResult> {
        let cwd = input.cwd.as_path();
        let name = input.ref_name.as_str();
        let remote_ref = format!("refs/remotes/{name}");
        let exists = |operation, full: String| {
            let cmd = Cmd::new(operation, cwd, ["show-ref", "--verify", "--quiet", &full])
                .timeout(REF_TIMEOUT);
            self.succeeds(cmd, cancel)
        };
        let (local, remote) = tokio::try_join!(
            exists(
                "GitVcsDriver.switchRef.localInputExists",
                format!("refs/heads/{name}")
            ),
            exists("GitVcsDriver.switchRef.remoteExists", remote_ref.clone()),
        )?;
        let remote_only = remote && !local;

        let tracking = if remote_only {
            // `:short` prefixes a name a tag shares with `heads/`, so names are unambiguous here.
            let cmd = Cmd::new(
                "GitVcsDriver.switchRef.localTrackingBranch",
                cwd,
                [
                    "for-each-ref",
                    "--format=%(refname:lstrip=2)\t%(upstream)",
                    "refs/heads",
                ],
            )
            .timeout(REF_TIMEOUT)
            .allow_failure();
            let listed = self.exec(cmd, cancel).await?;
            (listed.exit_code == 0)
                .then(|| tracking_branch_of(&listed.stdout, &remote_ref))
                .flatten()
        } else {
            None
        };
        let candidate = if remote_only && tracking.is_none() {
            let cmd = Cmd::new("GitVcsDriver.switchRef.remoteNames", cwd, ["remote"])
                .timeout(REF_TIMEOUT)
                .allow_failure();
            let listed = self.exec(cmd, cancel).await?;
            let remotes = if listed.exit_code == 0 {
                parse_remote_names(&listed.stdout)
            } else {
                Vec::new()
            };
            parse_remote_ref(name, &remotes)
                .map(|parsed| parsed.branch_name)
                .or_else(|| {
                    name.split_once('/')
                        .filter(|(remote, branch)| !remote.is_empty() && !branch.is_empty())
                        .map(|(_, branch)| branch.to_owned())
                })
        } else {
            None
        };
        let new_tracking = match &candidate {
            Some(candidate)
                if !exists(
                    "GitVcsDriver.switchRef.localTrackedBranchTargetExists",
                    format!("refs/heads/{candidate}"),
                )
                .await? =>
            {
                Some(candidate.as_str())
            }
            _ => None,
        };

        let checkout: Vec<&str> = if local {
            vec!["checkout", name]
        } else if let Some(new) = new_tracking {
            vec!["checkout", new]
        } else if remote && tracking.is_none() {
            match &candidate {
                Some(candidate) => {
                    vec!["checkout", "--track", "-b", candidate, &remote_ref]
                }
                None => vec!["checkout", "--track", name],
            }
        } else if let Some(tracking) = tracking.as_deref().filter(|_| remote) {
            vec!["checkout", tracking]
        } else {
            vec!["checkout", name]
        };
        refuse_option_like(
            "GitVcsDriver.switchRef",
            cwd,
            checkout.last().copied().unwrap_or_default(),
        )?;

        // Created before the checkout so the shared config lock is not held while files are
        // written. Not rolled back on failure: a post-checkout hook may already have switched.
        if let Some(new) = new_tracking {
            let create = Cmd::new(
                "GitVcsDriver.switchRef.createTrackingBranch",
                cwd,
                ["branch", "--no-track", "--", new, &remote_ref],
            )
            .fallback("git branch create failed");
            self.exec(create, cancel).await?;
            // An untracked branch of this name would make every later switch detach.
            let track = Cmd::new(
                "GitVcsDriver.switchRef.trackRemote",
                cwd,
                [
                    "branch",
                    &format!("--set-upstream-to={remote_ref}"),
                    "--",
                    new,
                ],
            )
            .writes_shared_config();
            if let Err(error) = self.exec_retrying_config_lock(track, cancel).await {
                let remove = Cmd::new(
                    "GitVcsDriver.switchRef.removeUntrackedBranch",
                    cwd,
                    [
                        "update-ref",
                        "-d",
                        &format!("refs/heads/{new}"),
                        &remote_ref,
                    ],
                )
                .allow_failure();
                // The caller may have cancelled; the branch still has to go.
                if let Err(cleanup) = self.exec(remove, &CancellationToken::new()).await {
                    tracing::warn!(%cleanup, "could not remove the branch that follows nothing");
                }
                return Err(error);
            }
        }

        // A stale ref must not turn into a path checkout that discards local edits.
        let mut args = checkout.clone();
        args.push("--");
        // Killing a checkout midway leaves a half-updated working tree, so no timeout.
        let mut cmd = Cmd::new("GitVcsDriver.switchRef.checkout", cwd, args)
            .no_timeout()
            .allow_failure();
        // Creating a branch writes its upstream; Git also guesses a remote branch for a
        // missing name.
        if checkout.get(1) == Some(&"--track") || (!local && !remote) {
            cmd = cmd.writes_shared_config();
        }
        let output = self.exec(cmd.clone(), cancel).await?;
        if output.exit_code != 0 {
            let error = GitCommandError {
                reason: classify_git_failure(&output.stderr),
                ..cmd.failed(&output, checkout_failure_detail(&output.stderr))
            };
            return Err(error.into());
        }
        let current = Cmd::new(
            "GitVcsDriver.switchRef.currentBranch",
            cwd,
            ["branch", "--show-current"],
        );
        let stdout = self.stdout(current, cancel).await?;
        let branch = trim_ascii(&stdout);
        Ok(SwitchRefResult {
            ref_name: (!branch.is_empty()).then(|| branch.to_owned()),
        })
    }

    /// `requested`, or the first free variant of it.
    async fn available_branch_name(
        &self,
        cwd: &Path,
        requested: &str,
        cancel: &CancellationToken,
    ) -> Result<String> {
        // Exceeding the limit fails, so the set is never built from a partial list.
        let cmd = Cmd::new(
            "GitVcsDriver.resolveAvailableBranchName",
            cwd,
            ["for-each-ref", "--format=%(refname:strip=2)", "refs/heads/"],
        )
        .max_output(BRANCH_LIST_MAX_OUTPUT_BYTES);
        let stdout = self.stdout(cmd, cancel).await?;
        // Case variants are reserved too: loose refs can sit on case-insensitive filesystems.
        let branches: HashSet<String> = stdout
            .split('\n')
            .filter(|name| !name.is_empty())
            .map(str::to_lowercase)
            .collect();
        // A branch nested under a name blocks it as surely as one with the name.
        let mut blocked: HashSet<&str> = branches.iter().map(String::as_str).collect();
        for branch in &branches {
            blocked.extend(branch.match_indices('/').map(|(at, _)| &branch[..at]));
        }
        // An ancestor ref blocks every suffix beneath it, so flatten to a sibling.
        let below_branch = requested
            .match_indices('/')
            .any(|(at, _)| branches.contains(&requested[..at].to_lowercase()));
        let desired = if below_branch {
            requested.replace('/', "-")
        } else {
            requested.to_owned()
        };
        if !blocked.contains(desired.to_lowercase().as_str()) {
            return Ok(desired);
        }
        let mut suffix = 1_u64;
        loop {
            let candidate = format!("{desired}-{suffix}");
            if !blocked.contains(candidate.to_lowercase().as_str()) {
                return Ok(candidate);
            }
            suffix += 1;
        }
    }

    /// # Errors
    /// If git cannot rename the branch.
    pub async fn rename_branch(
        &self,
        input: &RenameBranchInput,
        cancel: &CancellationToken,
    ) -> Result<RenameBranchResult> {
        let result = self.rename_branch_unchecked(input, cancel).await;
        self.invalidate_after(&input.cwd).await;
        result
    }

    async fn rename_branch_unchecked(
        &self,
        input: &RenameBranchInput,
        cancel: &CancellationToken,
    ) -> Result<RenameBranchResult> {
        let cwd = input.cwd.as_path();
        let old = input.old_branch.as_str();
        if old == input.new_branch {
            return Ok(RenameBranchResult {
                branch: input.new_branch.clone(),
            });
        }
        // Parallel launches often generate the same name; picking it under the lock that
        // serializes the renames keeps a second one from choosing a name about to be taken.
        let _lock = self.lock_shared_config(cwd, cancel).await?;
        let target = if input.exact_name {
            input.new_branch.clone()
        } else {
            self.available_branch_name(cwd, &input.new_branch, cancel)
                .await?
        };
        let cmd = Cmd::new(
            "GitVcsDriver.renameBranch",
            cwd,
            ["branch", "-m", "--", old, &target],
        )
        .timeout(BRANCH_TIMEOUT)
        .fallback("git branch rename failed");
        if let Err(error) = self.exec(cmd, cancel).await {
            // Git exits non-zero after moving the ref when it cannot rewrite the locked config.
            let moved = tokio::try_join!(
                self.branch_exists(cwd, old, cancel),
                self.branch_exists(cwd, &target, cancel)
            );
            if !matches!(moved, Ok((false, true))) {
                return Err(error);
            }
            tracing::warn!("renamed the branch but could not move its config entries");
        }
        Ok(RenameBranchResult { branch: target })
    }

    /// # Errors
    /// If git will not delete the branch.
    pub async fn delete_local_branch(
        &self,
        input: &DeleteBranchInput,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let flag = if input.force { "-D" } else { "-d" };
        // Under contention Git deletes the ref but keeps its config section.
        let cmd = Cmd::new(
            "GitVcsDriver.deleteLocalBranch",
            &input.cwd,
            ["branch", flag, "--", &input.ref_name],
        )
        .timeout(BRANCH_TIMEOUT)
        .fallback("git branch delete failed")
        .writes_shared_config();
        let result = self.exec(cmd, cancel).await;
        self.invalidate_after(&input.cwd).await;
        result.map(drop)
    }

    /// # Errors
    /// If git cannot create the repository.
    pub async fn init_repo(&self, cwd: &Path, cancel: &CancellationToken) -> Result<()> {
        let cmd = Cmd::new("GitVcsDriver.initRepo", cwd, ["init"])
            .timeout(BRANCH_TIMEOUT)
            .fallback("git init failed");
        let result = self.exec(cmd, cancel).await;
        self.invalidate_refs(cwd).await;
        result.map(drop)
    }

    /// # Errors
    /// If git cannot list the branches.
    pub async fn list_local_branch_names(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<Vec<String>> {
        let cmd = Cmd::new(
            "GitVcsDriver.listLocalBranchNames",
            cwd,
            [
                "branch",
                "--list",
                "--no-column",
                "--format=%(refname:lstrip=2)",
            ],
        );
        Ok(parse_remote_names_in_git_order(
            &self.stdout(cmd, cancel).await?,
        ))
    }

    /// Fails unless `cwd` is in a repository, as requests that need one do.
    ///
    /// # Errors
    /// With the request's operation name when there is no repository.
    pub async fn require_repository(
        &self,
        operation: &'static str,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let error = |detail: String| GitCommandError {
            command: "vcs-route".to_owned(),
            ..GitCommandError::new(operation, cwd, detail)
        };
        match repo::detect_repository(self.git(), cwd, cancel).await {
            Ok(Some(_)) => Ok(()),
            Ok(None) => Err(error(
                "Failed to resolve the VCS driver for this Git command.".to_owned(),
            )
            .into()),
            Err(crate::error::VcsError::Cancelled) => Err(crate::driver::DriverError::Cancelled),
            Err(cause) => Err(error(cause.detail()).into()),
        }
    }

    /// Whether `name` resolves to a commit.
    ///
    /// # Errors
    /// If git cannot run.
    pub async fn has_commit(
        &self,
        cwd: &Path,
        name: &str,
        cancel: &CancellationToken,
    ) -> Result<bool> {
        let commit = format!("{name}^{{commit}}");
        let cmd = Cmd::new(
            "GitWorkflowService.hasCommit",
            cwd,
            ["rev-parse", "--verify", &commit],
        );
        self.succeeds(cmd, cancel).await
    }

    /// Whether any branch, remote branch or tag ends in `name`.
    ///
    /// # Errors
    /// If git cannot list refs.
    pub async fn has_ref_named(
        &self,
        cwd: &Path,
        name: &str,
        cancel: &CancellationToken,
    ) -> Result<bool> {
        // Pattern characters would widen the match.
        if name.contains(['*', '?', '[', '\\']) {
            return Ok(false);
        }
        let pattern = format!("refs/**/{name}");
        let cmd = Cmd::new(
            "GitWorkflowService.hasRefNamed",
            cwd,
            ["for-each-ref", "--count=1", "--format=%(refname)", &pattern],
        );
        Ok(!self.stdout(cmd, cancel).await?.trim().is_empty())
    }

    /// The checked-out branch of a checkout; `None` when detached.
    ///
    /// # Errors
    /// If Git cannot say, which is not the same as detached.
    pub async fn checked_out_branch(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<Option<String>> {
        let cmd = Cmd::new(
            "GitWorkflowService.currentBranch",
            cwd,
            ["symbolic-ref", "--quiet", "HEAD"],
        )
        .timeout(REF_TIMEOUT)
        .allow_failure();
        let output = self.exec(cmd.clone(), cancel).await?;
        match output.exit_code {
            0 => {
                let full = trim_ascii(&output.stdout);
                let name = full.strip_prefix("refs/heads/").unwrap_or(full);
                Ok((!name.is_empty()).then(|| name.to_owned()))
            }
            1 => Ok(None),
            _ => Err(GitCommandError {
                command: "git symbolic-ref".to_owned(),
                ..cmd.failed(&output, "Failed to read the checked-out branch.")
            }
            .into()),
        }
    }

    /// The checkout's own HEAD file, inside a linked worktree's admin directory when there is one.
    pub async fn head_path(&self, cwd: &Path, cancel: &CancellationToken) -> Option<PathBuf> {
        // Clients keep watching threads whose worktree was removed; spawning there fails noisily.
        if !tokio::fs::try_exists(cwd).await.unwrap_or(true) {
            return None;
        }
        let cmd = Cmd::new(
            "GitWorkflowService.headPath",
            cwd,
            ["rev-parse", "--path-format=absolute", "--git-path", "HEAD"],
        )
        .allow_failure();
        let output = self.exec(cmd, cancel).await.ok()?;
        let path = output.stdout.trim();
        (output.exit_code == 0 && !path.is_empty()).then(|| PathBuf::from(path))
    }
}

/// The operation names one branch creation reports.
pub(crate) struct BranchOperations {
    pub(crate) create: &'static str,
    pub(crate) resolve: &'static str,
    pub(crate) track: &'static str,
}

pub(crate) fn git_dir_args(git_dir: Option<&Path>) -> Vec<std::ffi::OsString> {
    git_dir.map_or_else(Vec::new, |dir| {
        vec!["--git-dir".into(), dir.as_os_str().to_owned()]
    })
}

fn parse_upstream_ref(line: &str, spec: &str) -> Option<String> {
    let full = trim_ascii(line);
    let name = full
        .strip_prefix("refs/remotes/")
        .or_else(|| full.strip_prefix("refs/heads/"))
        .unwrap_or(full);
    (!name.is_empty() && name != spec).then(|| name.to_owned())
}

/// The first local branch that follows `upstream`, from "name<TAB>upstream" lines.
fn tracking_branch_of(listing: &str, upstream: &str) -> Option<String> {
    listing.split('\n').map(trim_ascii).find_map(|line| {
        let (branch, follows) = line.split_once('\t')?;
        (!branch.is_empty() && follows.split('\t').next() == Some(upstream))
            .then(|| branch.to_owned())
    })
}
