//! Starting a chat from a pull request: its head checked out here or in a worktree of its own.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;
use vanish_git::branches::SwitchRefInput;
use vanish_git::sync::RefreshBranchInput;
use vanish_git::worktree::{CreateWorktreeInput, CreateWorktreeOptions};
use vanish_git::{GitCommand, branch_name};

use crate::api::interactive;
use crate::error::{Error, Result};
use crate::model::State;
use crate::pull::{PullRef, PullRequest};
use crate::repo::{self, Locator, Reference};
use crate::source::SourceControl;
use crate::value::{text, trimmed};

const IN_MAIN_REPO: &str = "This PR branch is already checked out in the main repo. Use Local, or switch the main repo off that branch before creating a worktree thread.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckoutMode {
    Local,
    Worktree,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreparedThread {
    pub pull_request: PullRequest,
    pub branch: String,
    /// `None` when checked out in the project's own folder.
    pub worktree_path: Option<PathBuf>,
    pub is_on_pull_request_head: bool,
    /// The core runs the project's setup script in the worktree: it is new, or its head moved.
    #[serde(skip)]
    pub run_setup_script: bool,
}

/// A git failure in its own words.
fn said<T>(result: std::result::Result<T, impl std::fmt::Display>) -> Result<T> {
    result.map_err(|error| Error::failed(error.to_string()))
}

fn is_commit_sha(value: &str) -> bool {
    (7..=64).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The branch a pull request's worktree is on. A fork's gets a name of its own, which must not be
/// a path above or below an existing branch.
fn worktree_branch_name(pull: &PullRequest, taken: &HashSet<String>) -> String {
    if !pull.is_cross_repository {
        return pull.head_branch.clone();
    }
    // vanish-git offers the sanitized fragment only under the `feature/` folder.
    let name = branch_name::feature_branch_name(&pull.head_branch);
    let suffix = match name.strip_prefix("feature/") {
        Some(fragment) if !pull.head_branch.to_lowercase().starts_with("feature/") => fragment,
        _ => &name,
    };
    let creatable = |name: &str| {
        !name
            .match_indices('/')
            .any(|(at, _)| taken.contains(&name[..at]))
            && !taken
                .iter()
                .any(|branch| branch.starts_with(&format!("{name}/")))
    };
    let preferred = format!("vanish/pr-{}/{suffix}", pull.number);
    if creatable(&preferred) {
        return preferred;
    }
    let flat = format!("vanish-pr-{}-{}", pull.number, suffix.replace('/', "-"));
    (1..)
        .map(|attempt| match attempt {
            1 => flat.clone(),
            _ => format!("{flat}-{attempt}"),
        })
        .find(|name| creatable(name))
        .unwrap_or(flat)
}

fn head_ref(pull: &PullRequest) -> String {
    format!("refs/pull/{}/head", pull.number)
}

impl SourceControl {
    /// The pull request a person or an agent names: `#12`, `12`, its URL or its head branch.
    ///
    /// # Errors
    /// When there is none, or GitHub cannot be asked.
    pub async fn pull_request_named(&self, cwd: &Path, reference: &str) -> Result<PullRequest> {
        interactive(async {
            let (locator, number) = match repo::parse_reference(reference) {
                Reference::Url(locator, number) => (locator, number),
                Reference::Number(number) => (self.own_repository(cwd).await?, number),
                Reference::Branch(branch) => {
                    let repository = self.own_repository(cwd).await?;
                    let found = self.heads(&repository, &branch).await?;
                    let open = found.iter().position(|pull| pull.state == State::Open);
                    return found
                        .into_iter()
                        .nth(open.unwrap_or(0))
                        .ok_or_else(|| Error::failed("No pull request has this head branch."));
                }
            };
            self.providers
                .pull_request(&PullRef {
                    host: locator.host.clone(),
                    repository: locator.name_with_owner(),
                    number,
                })
                .await
        })
        .await
    }

    async fn own_repository(&self, cwd: &Path) -> Result<Locator> {
        self.locate(cwd, None).await.ok_or_else(|| {
            Error::failed(
                "No signed-in source control provider matches this checkout's primary remote.",
            )
        })
    }

    /// Whether this checkout's `branch` was checked out from the pull request at `url`.
    pub async fn checked_out_pull_request(&self, cwd: &Path, branch: &str, url: &str) -> bool {
        let key = format!("branch.{branch}.vanish-pull-request");
        let held = self
            .driver
            .read_config_value(cwd, &key, &CancellationToken::new())
            .await;
        held.ok().flatten().as_deref() == Some(url)
    }

    /// Checks the pull request out for a chat.
    ///
    /// # Errors
    /// When it cannot be found, or git refuses.
    pub async fn prepare_pull_request_thread(
        &self,
        cwd: &Path,
        reference: &str,
        mode: CheckoutMode,
        options: &CreateWorktreeOptions,
        cancel: &CancellationToken,
    ) -> Result<PreparedThread> {
        let prepared = interactive(async {
            let pull = self.pull_request_named(cwd, reference).await?;
            let prepared = match mode {
                CheckoutMode::Local => self.check_out_here(cwd, pull, cancel).await?,
                CheckoutMode::Worktree => {
                    self.check_out_in_worktree(cwd, pull, options, cancel)
                        .await?
                }
            };
            // Cleanup and settling look for this; the checkout is good without it.
            let key = format!("branch.{}.vanish-pull-request", prepared.branch);
            let url = &prepared.pull_request.url;
            if let Err(error) = self.driver.write_config_value(cwd, &key, url, cancel).await {
                tracing::warn!(%error, "could not mark the pull request branch");
            }
            Ok(prepared)
        })
        .await;
        self.forget_branches(cwd);
        self.driver.invalidate_refs(cwd).await;
        prepared
    }

    /// The remote that names `repository` on `host`.
    async fn remote_for(&self, cwd: &Path, host: &str, repository: &str) -> Option<String> {
        let list = self.read_git(cwd, &["remote", "-v"]).await;
        if repo::is_gitea(host) {
            for (name, url) in repo::parse_fetch_remotes(&list) {
                if let Some(found) = self.providers.gitea.locate(url).await
                    && found.host == host
                    && found.name_with_owner().eq_ignore_ascii_case(repository)
                {
                    return Some(name.to_owned());
                }
            }
            return None;
        }
        repo::parse_fetch_remotes(&list)
            .into_iter()
            .find(|(_, url)| {
                let normalized = vanish_git::remote_url::normalize_git_remote_url(url);
                let (written, path) = normalized.split_once('/').unwrap_or_default();
                repo::api_host_for_remote(url).as_deref().unwrap_or(written) == host
                    && path.eq_ignore_ascii_case(repository)
            })
            .map(|(name, _)| name.to_owned())
    }

    /// The remote of the repository the pull request is in.
    async fn base_remote(
        &self,
        cwd: &Path,
        pull: &PullRequest,
        cancel: &CancellationToken,
    ) -> Result<String> {
        match self.remote_for(cwd, &pull.host, &pull.repository).await {
            Some(name) => Ok(name),
            None if repo::is_gitea(&pull.host) => Err(Error::failed(
                "The pull request's repository has no matching remote.",
            )),
            None => said(self.driver.resolve_primary_remote_name(cwd, cancel).await),
        }
    }

    /// The remote of the repository the head lives in, added when there is none yet.
    async fn head_remote(
        &self,
        cwd: &Path,
        pull: &PullRequest,
        cancel: &CancellationToken,
    ) -> Result<String> {
        let gone = || Error::failed("The pull request's source repository is gone.");
        let name = pull.head_repository.as_deref().ok_or_else(gone)?;
        if let Some(known) = self.remote_for(cwd, &pull.host, name).await {
            return Ok(known);
        }
        let found = self.providers.repository(&pull.host, name).await?;
        let primary = said(self.driver.resolve_primary_remote_name(cwd, cancel).await)?;
        let origin = self
            .read_git(
                cwd,
                &["config", "--get-all", &format!("remote.{primary}.url")],
            )
            .await;
        let ssh = origin.lines().next().is_some_and(repo::is_ssh_url);
        let url = text(&found, if ssh { "ssh_url" } else { "html_url" });
        let preferred = pull.head_repository_owner.as_deref().unwrap_or("fork");
        said(self.driver.ensure_remote(cwd, preferred, url, cancel).await)
    }

    async fn head_commit(
        &self,
        cwd: &Path,
        pull: &PullRequest,
        cancel: &CancellationToken,
    ) -> Result<String> {
        let remote = self.base_remote(cwd, pull, cancel).await?;
        said(
            self.driver
                .fetch_ref_commit(cwd, Some(&remote), &head_ref(pull), cancel)
                .await,
        )
    }

    /// Makes `branch` follow the head branch, so that a later push goes to the pull request. A
    /// failure leaves a usable checkout.
    async fn follow_head(
        &self,
        cwd: &Path,
        pull: &PullRequest,
        branch: &str,
        cancel: &CancellationToken,
    ) {
        let follow = async {
            let remote = self.head_remote(cwd, pull, cancel).await?;
            said(
                self.driver
                    .fetch_remote_tracking_branch(cwd, &remote, &pull.head_branch, cancel)
                    .await,
            )?;
            said(
                self.driver
                    .set_branch_upstream(cwd, branch, &remote, &pull.head_branch, cancel)
                    .await,
            )
        };
        if let Err(error) = follow.await {
            tracing::warn!(branch, %error, "could not follow the pull request's head branch");
        }
    }

    async fn commit_of(
        &self,
        cwd: &Path,
        revision: &str,
        cancel: &CancellationToken,
    ) -> Option<String> {
        self.driver.resolve_commit(cwd, revision, cancel).await.ok()
    }

    async fn check_out_here(
        &self,
        cwd: &Path,
        pull: PullRequest,
        cancel: &CancellationToken,
    ) -> Result<PreparedThread> {
        let changes = self
            .read_git(cwd, &["status", "--porcelain", "--untracked-files=no"])
            .await;
        if !changes.trim().is_empty() {
            return Err(Error::failed(format!(
                "This repository has uncommitted changes. Commit or stash them before checking out pull request #{} here, or check it out in its own folder.",
                pull.number
            )));
        }

        // A fork's default branch takes its owner's name, so it does not collide with ours.
        let mut local = pull.head_branch.clone();
        if pull.is_cross_repository
            && let Some(owner) = &pull.head_repository_owner
        {
            let base = self
                .providers
                .repository(&pull.host, &pull.repository)
                .await?;
            if trimmed(&base, "default_branch").as_ref() == Some(&pull.head_branch) {
                local = format!("{owner}/{local}");
            }
        }
        let exists = said(self.driver.list_local_branch_names(cwd, cancel).await)?.contains(&local);

        // The head as a remote branch, or failing that the ref GitHub keeps for every pull request.
        let mut tracked = None;
        if let Ok(remote) = self.head_remote(cwd, &pull, cancel).await
            && self
                .driver
                .fetch_remote_tracking_branch(cwd, &remote, &pull.head_branch, cancel)
                .await
                .is_ok()
        {
            tracked = Some(remote);
        }
        let target = match &tracked {
            Some(remote) => format!("refs/remotes/{remote}/{}", pull.head_branch),
            None => self.head_commit(cwd, &pull, cancel).await?,
        };
        if !exists {
            said(
                self.driver
                    .create_branch(cwd, &local, &target, cancel)
                    .await,
            )?;
        }
        let switch = SwitchRefInput {
            cwd: cwd.to_path_buf(),
            ref_name: local.clone(),
        };
        said(self.driver.switch_ref(&switch, cancel).await)?;
        if exists {
            let merge = GitCommand::new("GitHub.checkoutPullRequest.sync", cwd)
                .args(["merge", "--ff-only", "--quiet"])
                .arg(&target);
            said(self.git.run(merge, cancel).await)?;
            self.driver.invalidate_refs(cwd).await;
        }
        if let Some(remote) = &tracked {
            said(
                self.driver
                    .set_branch_upstream(cwd, &local, remote, &pull.head_branch, cancel)
                    .await,
            )?;
        }

        // The pull request's recorded head, where the branch can move there without losing work.
        let mut on_head = false;
        if let Some(head) = pull.head_sha.as_deref().filter(|sha| is_commit_sha(sha))
            && self.commit_of(cwd, head, cancel).await.is_some()
        {
            let refresh = RefreshBranchInput {
                cwd: cwd.to_path_buf(),
                target_commit: head.to_owned(),
                branch: None,
                reset_when_head_commit: None,
            };
            let refreshed = self
                .driver
                .refresh_checked_out_branch(&refresh, cancel)
                .await;
            on_head = refreshed.is_ok_and(|refreshed| refreshed.on_target);
        }
        Ok(PreparedThread {
            pull_request: pull,
            branch: local,
            worktree_path: None,
            is_on_pull_request_head: on_head,
            run_setup_script: false,
        })
    }

    /// The worktree that has `branch` checked out.
    async fn worktree_of(&self, cwd: &Path, branch: &str) -> Option<PathBuf> {
        let reference = format!("refs/heads/{branch}");
        let lines = self
            .read_git(
                cwd,
                &[
                    "for-each-ref",
                    "--format=%(refname)%00%(worktreepath)",
                    &reference,
                ],
            )
            .await;
        let path = lines
            .lines()
            .filter_map(|line| line.split_once('\0'))
            .find(|(name, path)| *name == reference && !path.is_empty())
            .map(|(_, path)| PathBuf::from(path))?;
        // A worktree whose folder was deleted holds nothing.
        tokio::fs::try_exists(&path).await.ok()?.then_some(path)
    }

    /// Where the head should be: the pull request's own ref, the only thing that certainly names
    /// it, else its recorded commit once it is closed or merged.
    async fn refresh_target(
        &self,
        cwd: &Path,
        pull: &PullRequest,
        cancel: &CancellationToken,
    ) -> Option<String> {
        match self.head_commit(cwd, pull, cancel).await {
            Ok(commit) => Some(commit),
            Err(_) => match (pull.state, pull.head_sha.as_deref()) {
                (State::Open, _) => self.commit_of(cwd, "@{upstream}", cancel).await,
                (_, Some(head)) => self.commit_of(cwd, head, cancel).await,
                _ => None,
            },
        }
    }

    async fn check_out_in_worktree(
        &self,
        cwd: &Path,
        pull: PullRequest,
        options: &CreateWorktreeOptions,
        cancel: &CancellationToken,
    ) -> Result<PreparedThread> {
        let root = self.read_git(cwd, &["rev-parse", "--show-toplevel"]).await;
        let root = said(tokio::fs::canonicalize(root.trim_end_matches('\n')).await)?;
        let taken: HashSet<String> = said(self.driver.list_local_branch_names(cwd, cancel).await)?
            .into_iter()
            .collect();
        let branch = worktree_branch_name(&pull, &taken);

        if let Some(path) = self.worktree_of(cwd, &branch).await {
            if tokio::fs::canonicalize(&path).await.ok() == Some(root) {
                return Err(Error::failed(IN_MAIN_REPO));
            }
            // Git refuses to move a checked-out branch, so a reused checkout moves from inside.
            let before = self.commit_of(&path, "@{upstream}", cancel).await;
            self.follow_head(&path, &pull, &branch, cancel).await;
            let mut moved = false;
            let mut on_target = false;
            if let Some(target) = self.refresh_target(&path, &pull, cancel).await {
                let refresh = RefreshBranchInput {
                    cwd: path.clone(),
                    target_commit: target,
                    branch: Some(branch.clone()),
                    reset_when_head_commit: before,
                };
                match self
                    .driver
                    .refresh_checked_out_branch(&refresh, cancel)
                    .await
                {
                    Ok(refreshed) => (moved, on_target) = (refreshed.moved, refreshed.on_target),
                    Err(error) => tracing::warn!(%error, "could not refresh the reused worktree"),
                }
            }
            return Ok(PreparedThread {
                pull_request: pull,
                branch,
                worktree_path: Some(path),
                is_on_pull_request_head: on_target,
                run_setup_script: moved,
            });
        }

        let settled = pull
            .head_sha
            .clone()
            .filter(|sha| pull.state != State::Open && is_commit_sha(sha));
        let existed = taken.contains(&branch);
        let mut on_head = true;
        if existed {
            // Moved before the worktree exists, so its submodules match what it ends on.
            on_head = self.advance(cwd, &pull, &branch, cancel).await;
        } else if let Some(head) = &settled {
            self.branch_at_recorded_head(cwd, &pull, head, &branch, cancel)
                .await?;
        } else {
            self.branch_at_head(cwd, &pull, &branch, cancel).await?;
        }
        let input = CreateWorktreeInput {
            cwd: cwd.to_path_buf(),
            ref_name: branch,
            new_ref_name: None,
            base_ref_name: None,
            path: None,
        };
        let created = said(self.driver.create_worktree(&input, options, cancel).await)?.worktree;
        let path = PathBuf::from(created.path);
        if !existed {
            self.follow_head(&path, &pull, &created.ref_name, cancel)
                .await;
            // Another checkout can move a same-repository branch while it is being set up.
            if let Some(head) = &settled {
                on_head = self.commit_of(&path, "HEAD", cancel).await
                    == self.commit_of(&path, head, cancel).await;
            }
        }
        Ok(PreparedThread {
            pull_request: pull,
            branch: created.ref_name,
            worktree_path: Some(path),
            is_on_pull_request_head: on_head,
            run_setup_script: true,
        })
    }

    /// Brings a branch that already exists, and is checked out nowhere, to the head, unless that
    /// would lose commits that were never published. Returns whether it is on the head.
    async fn advance(
        &self,
        cwd: &Path,
        pull: &PullRequest,
        branch: &str,
        cancel: &CancellationToken,
    ) -> bool {
        let upstream = format!("{branch}@{{upstream}}");
        let before = self.commit_of(cwd, &upstream, cancel).await;
        self.follow_head(cwd, pull, branch, cancel).await;
        let Some(current) = self.commit_of(cwd, branch, cancel).await else {
            return false;
        };
        // A closed or merged pull request only confirms a branch already on its head.
        if pull.state != State::Open {
            return pull.head_sha.as_deref() == Some(current.as_str());
        }
        let Ok(target) = self.head_commit(cwd, pull, cancel).await else {
            return false;
        };
        if pull.head_sha.as_ref().is_some_and(|head| *head != target) {
            return false;
        }
        if current == target {
            return true;
        }
        let behind = GitCommand::new("GitHub.advancePullRequestBranch", cwd)
            .args(["merge-base", "--is-ancestor", &current, &target])
            .allow_failure();
        let behind = self.git.run(behind, cancel).await;
        let published = !self
            .read_git(
                cwd,
                &["for-each-ref", "--contains", &current, "refs/remotes"],
            )
            .await
            .is_empty();
        let safe = behind.is_ok_and(|out| out.exit_code == 0)
            || published
            || before.as_deref() == Some(current.as_str());
        if !safe {
            return false;
        }
        let force = GitCommand::new("GitHub.advancePullRequestBranch", cwd)
            .args(["branch", "--force", branch, &target]);
        let moved = self.git.run(force, cancel).await.is_ok();
        self.driver.invalidate_refs(cwd).await;
        moved
    }

    /// A closed or merged pull request's head branch may have moved on, so its branch starts at
    /// the commit GitHub recorded.
    async fn branch_at_recorded_head(
        &self,
        cwd: &Path,
        pull: &PullRequest,
        head: &str,
        branch: &str,
        cancel: &CancellationToken,
    ) -> Result<()> {
        if self.commit_of(cwd, head, cancel).await.is_none() {
            let _ = self.head_commit(cwd, pull, cancel).await;
        }
        if self.commit_of(cwd, head, cancel).await.is_none()
            && let Ok(remote) = self.head_remote(cwd, pull, cancel).await
        {
            let _ = self
                .driver
                .fetch_remote_tracking_branch(cwd, &remote, &pull.head_branch, cancel)
                .await;
        }
        let Some(commit) = self.commit_of(cwd, head, cancel).await else {
            return Err(Error::failed(format!(
                "Pull request #{} is no longer open, and the commit it ended on is gone from its host, so it can't be checked out.",
                pull.number
            )));
        };
        said(
            self.driver
                .create_branch(cwd, branch, &commit, cancel)
                .await,
        )
    }

    /// Creates `branch` from the head branch, or from GitHub's ref for the pull request.
    async fn branch_at_head(
        &self,
        cwd: &Path,
        pull: &PullRequest,
        branch: &str,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let from_branch = async {
            let remote = self.head_remote(cwd, pull, cancel).await?;
            said(
                self.driver
                    .fetch_remote_branch(cwd, &remote, &pull.head_branch, branch, cancel)
                    .await,
            )?;
            said(
                self.driver
                    .set_branch_upstream(cwd, branch, &remote, &pull.head_branch, cancel)
                    .await,
            )
        };
        let Err(first) = from_branch.await else {
            return Ok(());
        };
        let from_ref = async {
            let remote = self.base_remote(cwd, pull, cancel).await?;
            said(
                self.driver
                    .fetch_ref_into_branch(cwd, Some(&remote), &head_ref(pull), branch, cancel)
                    .await,
            )
        };
        from_ref.await.map_err(|second| {
            Error::failed(format!(
                "Pull request #{} could not be fetched from its branch or from its ref: {first}; {second}",
                pull.number
            ))
        })
    }
}
