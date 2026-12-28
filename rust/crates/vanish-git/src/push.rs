//! Where a branch is pushed, and the push.

use std::path::Path;
use std::time::Duration;

use serde::Serialize;
use tokio_util::sync::CancellationToken;

use crate::error::GitFailureReason;
use crate::exec::{Call, CommitDriver, DriverError, Output};
use crate::text::trim_ascii;

const NETWORK_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const CONFIG_LOCK_RETRIES: usize = 10;
const CONFIG_LOCK_DELAY: Duration = Duration::from_millis(50);

/// The checkout as remote status reads it right before a push, after refreshing the upstream.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PushState {
    /// `None` on a detached HEAD.
    pub branch: Option<String>,
    pub has_upstream: bool,
    pub upstream_ref: Option<String>,
    /// Against the upstream, or without one against the base branch.
    pub ahead_count: u64,
    pub behind_count: u64,
    /// Without an upstream: whether there is a base branch `ahead_count` was measured against.
    pub has_comparable_base: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PushStatus {
    Pushed,
    SkippedUpToDate,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PushResult {
    pub status: PushStatus,
    pub branch: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upstream_branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub set_upstream: Option<bool>,
}

struct Upstream {
    remote_name: String,
    branch_name: String,
    upstream_ref: String,
}

struct Destination {
    remote_name: String,
    branch_name: String,
    /// False only when HEAD goes to the head of its current `upstream`.
    publishes: bool,
    upstream: Option<Upstream>,
    push_remote: Option<String>,
}

#[derive(Clone, Copy)]
struct CheckedPush<'a> {
    primary: Option<&'a str>,
    lfs_confirmation: Option<&'a str>,
}

impl CommitDriver {
    /// Pushes the checked-out branch, or `fallback_branch` on a detached HEAD. Fails, pushing
    /// nothing, when the checkout is on another branch than `expected_branch`.
    ///
    /// # Errors
    /// If there is nothing to push from or to, the checkout moved, or git fails.
    pub async fn push_current_branch(
        &self,
        cwd: &Path,
        state: &PushState,
        fallback_branch: Option<&str>,
        expected_branch: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<PushResult, DriverError> {
        self.push_current_branch_with_lfs(
            cwd,
            state,
            fallback_branch,
            expected_branch,
            None,
            cancel,
        )
        .await
    }

    /// Push with confirmation of the reviewed LFS endpoint, if one was needed.
    ///
    /// # Errors
    /// If the destination changed or is unsafe, the checkout moved, or Git fails.
    pub async fn push_current_branch_with_lfs(
        &self,
        cwd: &Path,
        state: &PushState,
        fallback_branch: Option<&str>,
        expected_branch: Option<&str>,
        confirmed: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<PushResult, DriverError> {
        const OPERATION: &str = "GitVcsDriver.pushCurrentBranch";
        let refuse = |detail: String| -> DriverError {
            Call::new(OPERATION, cwd, ["push"]).error(detail).into()
        };
        if let Some(expected) = expected_branch
            && state.branch.as_deref() != Some(expected)
        {
            return Err(refuse(format!(
                "{expected} is no longer checked out at {}. Nothing was pushed.",
                cwd.display()
            )));
        }
        let Some(branch) = state
            .branch
            .as_deref()
            .or(fallback_branch)
            .filter(|branch| !branch.is_empty())
        else {
            return Err(refuse("Cannot push from detached HEAD.".to_owned()));
        };
        // The branch read above is compared and pushed by its own ref, so a checkout that changes
        // meanwhile cannot send, or vouch for, another branch's commits.
        let source = match &state.branch {
            Some(branch) => format!("refs/heads/{branch}"),
            None => "HEAD".to_owned(),
        };
        let result = |status, upstream_branch, set_upstream| PushResult {
            status,
            branch: branch.to_owned(),
            upstream_branch,
            set_upstream,
        };
        let up_to_date =
            |upstream_branch| Ok(result(PushStatus::SkippedUpToDate, upstream_branch, None));

        let no_local_delta = state.ahead_count == 0 && state.behind_count == 0;
        let primary = crate::homes::push_primary(&self.git, cwd, cancel).await?;
        let checked = CheckedPush {
            primary: primary.as_deref(),
            lfs_confirmation: confirmed,
        };
        let destination = match checked.primary {
            Some(remote) => Some(
                self.selected_destination(cwd, branch, remote, cancel)
                    .await?,
            ),
            None => {
                self.push_destination(cwd, branch, Some(state), cancel)
                    .await?
            }
        };
        if no_local_delta && state.has_upstream {
            match &destination {
                None => return up_to_date(state.upstream_ref.clone()),
                Some(destination) if primary.is_some() => {
                    // The status could still describe the mirror. Ask the primary
                    // for the exact tip without updating any tracking ref.
                    if self
                        .primary_is_current(cwd, destination, &source, cancel)
                        .await?
                    {
                        return up_to_date(Some(format!(
                            "{}/{}",
                            destination.remote_name, destination.branch_name
                        )));
                    }
                }
                Some(destination) => {
                    if let Some(push_remote) = &destination.push_remote {
                        let branch_name = &destination.branch_name;
                        let remote_ref = format!("{push_remote}/{branch_name}");
                        // The local ref can be stale when the branch was deleted or rewound
                        // elsewhere.
                        if self
                            .pushes_only_to_fetch_url(cwd, push_remote, cancel)
                            .await?
                            && self
                                .fetch_tracking_branch(cwd, push_remote, branch_name, cancel)
                                .await?
                            && self
                                .remote_ref_contains(cwd, &remote_ref, &source, cancel)
                                .await?
                        {
                            return up_to_date(Some(remote_ref));
                        }
                    } else if destination
                        .upstream
                        .as_ref()
                        .is_none_or(|upstream| upstream.remote_name != ".")
                        // A local upstream and a separate push URL both leave the publish
                        // destination unchecked.
                        && self
                            .pushes_only_to_fetch_url(cwd, &destination.remote_name, cancel)
                            .await?
                        // A branch that tracks a base has no remote branch of its own yet:
                        // nothing was deleted.
                        && (destination.publishes
                            || !self
                                .remote_branch_gone(
                                    cwd,
                                    &destination.remote_name,
                                    &destination.branch_name,
                                    cancel,
                                )
                                .await?)
                    {
                        return up_to_date(state.upstream_ref.clone());
                    }
                }
            }
        } else if no_local_delta && state.has_comparable_base && primary.is_none() {
            let Some(destination) = &destination else {
                return up_to_date(None);
            };
            // The configured diff base can contain HEAD while the publish branch is still behind.
            let remote_ref = format!("{}/{}", destination.remote_name, destination.branch_name);
            if self
                .remote_ref_contains(cwd, &remote_ref, &source, cancel)
                .await?
                && self
                    .pushes_only_to_fetch_url(cwd, &destination.remote_name, cancel)
                    .await?
            {
                return up_to_date(None);
            }
        }

        if destination.is_none()
            && (!state.has_upstream
                || self
                    .config_value(cwd, &format!("branch.{branch}.remote"), cancel)
                    .await?
                    .as_deref()
                    == Some("."))
        {
            return Err(refuse(
                "Cannot push because no git remote is configured for this repository.".to_owned(),
            ));
        }

        if let Some(destination) = &destination
            && destination.publishes
        {
            let remote = &destination.remote_name;
            let published = &destination.branch_name;
            // Publishing retargets the upstream, so preserve its comparison base first.
            if let Some(upstream) = &destination.upstream
                && self.branch_base(cwd, branch, cancel).await?.is_none()
            {
                self.write_config(
                    cwd,
                    &format!("branch.{branch}.vanish-merge-base"),
                    &upstream.branch_name,
                    cancel,
                )
                .await?;
                let ref_key = format!("branch.{branch}.vanish-merge-base-ref");
                if self.config_value(cwd, &ref_key, cancel).await?.is_none() {
                    let base = if upstream.remote_name == "." {
                        format!("refs/heads/{}", upstream.branch_name)
                    } else {
                        format!("refs/remotes/{}", upstream.upstream_ref)
                    };
                    self.write_config(cwd, &ref_key, &base, cancel).await?;
                }
            }
            let operation = if destination.upstream.is_some() {
                "GitVcsDriver.pushCurrentBranch.pushOwnBranch"
            } else {
                "GitVcsDriver.pushCurrentBranch.pushWithUpstream"
            };
            self.push_to(
                operation,
                cwd,
                remote,
                &format!("{source}:refs/heads/{published}"),
                checked,
                cancel,
            )
            .await?;
            let recorded = self
                .record_pushed_upstream(cwd, branch, remote, published, cancel)
                .await?;
            return Ok(result(
                PushStatus::Pushed,
                Some(format!("{remote}/{published}")),
                Some(recorded),
            ));
        }

        if let Some(destination) = &destination
            && let Some(upstream) = &destination.upstream
        {
            let remote = &destination.remote_name;
            let published = &destination.branch_name;
            self.push_to(
                "GitVcsDriver.pushCurrentBranch.pushUpstream",
                cwd,
                remote,
                &format!("{source}:refs/heads/{published}"),
                checked,
                cancel,
            )
            .await?;
            let upstream_branch = match destination.push_remote {
                Some(_) => format!("{remote}/{published}"),
                None => upstream.upstream_ref.clone(),
            };
            return Ok(result(
                PushStatus::Pushed,
                Some(upstream_branch),
                Some(false),
            ));
        }

        if let Some(expected) = expected_branch {
            // A plain push sends whatever is checked out now, which may no longer be it.
            return Err(refuse(format!(
                "Could not resolve where to push {expected}. Nothing was pushed."
            )));
        }
        let env = crate::lfs::guard_push(&self.git, cwd, None, confirmed, cancel).await?;
        if crate::homes::explicit_primary(&self.git, cwd, cancel)
            .await?
            .is_some()
        {
            return Err(refuse(
                "The primary remote changed. Review it and push again.".to_owned(),
            ));
        }
        let call = Call::new("GitVcsDriver.pushCurrentBranch.push", cwd, ["push"])
            .env(&env)
            .english()
            .timeout(None)
            .pushes();
        self.run(call, cancel).await?;
        Ok(result(
            PushStatus::Pushed,
            state.upstream_ref.clone(),
            Some(false),
        ))
    }

    async fn push_to(
        &self,
        operation: &'static str,
        cwd: &Path,
        remote: &str,
        refspec: &str,
        checked: CheckedPush<'_>,
        cancel: &CancellationToken,
    ) -> Result<(), DriverError> {
        let env = crate::lfs::guard_push(
            &self.git,
            cwd,
            Some(remote),
            checked.lfs_confirmation,
            cancel,
        )
        .await?;
        if crate::homes::push_primary(&self.git, cwd, cancel)
            .await?
            .as_deref()
            != checked.primary
            || checked.primary.is_some_and(|primary| primary != remote)
        {
            return Err(Call::new(operation, cwd, ["push"])
                .error("The primary remote changed. Review it and push again.")
                .into());
        }
        let call = Call::new(operation, cwd, ["push", "--", remote, refspec])
            .env(&env)
            .english()
            .timeout(None)
            .pushes();
        self.run(call, cancel).await.map(drop)
    }

    /// A differently named tracking branch is a base. Never publish a topic over
    /// that base, and keep the user's tracking settings when only the home differs.
    async fn selected_destination(
        &self,
        cwd: &Path,
        branch: &str,
        primary: &str,
        cancel: &CancellationToken,
    ) -> Result<Destination, DriverError> {
        let key = format!("branch.{branch}.remote");
        let merge_key = format!("branch.{branch}.merge");
        let (tracked, merge) = tokio::try_join!(
            self.config_value(cwd, &key, cancel),
            self.config_value(cwd, &merge_key, cancel),
        )?;
        let mut published = publish_branch_name(branch, primary);
        let mut publishes = true;
        let mut upstream = None;
        if let (Some(remote), Some(name)) = (
            tracked.as_deref(),
            merge
                .as_deref()
                .and_then(|r| r.strip_prefix("refs/heads/"))
                .filter(|v| !v.is_empty()),
        ) {
            let local = remote == ".";
            if local {
                published = branch;
            } else if is_alias_of_upstream_head(branch, name, &format!("{remote}/{name}")) {
                published = name;
                publishes = false;
            }
            upstream = Some(Upstream {
                remote_name: if local { "." } else { primary }.to_owned(),
                branch_name: name.to_owned(),
                upstream_ref: if local {
                    name.to_owned()
                } else {
                    format!("{primary}/{name}")
                },
            });
        }
        Ok(Destination {
            remote_name: primary.to_owned(),
            branch_name: published.to_owned(),
            publishes,
            upstream,
            push_remote: None,
        })
    }

    async fn primary_is_current(
        &self,
        cwd: &Path,
        destination: &Destination,
        source: &str,
        cancel: &CancellationToken,
    ) -> Result<bool, DriverError> {
        let full = format!("refs/heads/{}", destination.branch_name);
        let operation = "GitVcsDriver.pushCurrentBranch.primaryHead";
        let local = Call::new(operation, cwd, ["rev-parse", "--verify", source]);
        let primary = Call::new(
            operation,
            cwd,
            [
                "ls-remote",
                "--heads",
                "--",
                &destination.remote_name,
                &full,
            ],
        )
        .timeout(Some(NETWORK_TIMEOUT));
        let (head, listed) =
            tokio::try_join!(self.stdout(local, cancel), self.stdout(primary, cancel))?;
        let expected = format!("{}\t{full}", head.trim());
        Ok(listed.lines().any(|line| line == expected))
    }

    /// Resolve a publication before a push status is available, without refreshing any refs.
    pub(crate) async fn publication_remote(
        &self,
        cwd: &Path,
        branch: &str,
        cancel: &CancellationToken,
    ) -> Result<Option<String>, DriverError> {
        Ok(self
            .push_destination(cwd, branch, None, cancel)
            .await?
            .map(|destination| destination.remote_name))
    }

    async fn push_destination(
        &self,
        cwd: &Path,
        branch: &str,
        state: Option<&PushState>,
        cancel: &CancellationToken,
    ) -> Result<Option<Destination>, DriverError> {
        let remote_key = format!("branch.{branch}.remote");
        // Review reads the local tracking ref. At push time honor the refreshed status,
        // including a deleted upstream, and do not guess if the ref has since disappeared.
        let upstream_ref = if state.is_some_and(|s| !s.has_upstream) {
            None
        } else {
            let current = self.current_upstream_ref(cwd, branch, cancel).await?;
            if state.is_some() && current.is_none() {
                return Ok(None);
            }
            current
        };
        let Some(upstream_ref) = upstream_ref else {
            // A deleted upstream keeps its config: republish to it when it was this branch's own,
            // otherwise it was the base, so keep that before publishing.
            let mut gone_upstream = None;
            let mut gone_base = None;
            let merge_ref = self
                .config_value(cwd, &format!("branch.{branch}.merge"), cancel)
                .await?;
            let merge_branch = merge_ref
                .as_deref()
                .and_then(|merge| merge.strip_prefix("refs/heads/"))
                .filter(|merge| !merge.is_empty());
            let configured = self.config_value(cwd, &remote_key, cancel).await?;
            if let (Some(merge), Some(remote)) = (merge_branch, configured.as_deref())
                && remote != "."
            {
                let upstream_ref = format!("{remote}/{merge}");
                if is_alias_of_upstream_head(branch, merge, &upstream_ref) {
                    gone_upstream = Some((remote.to_owned(), merge.to_owned()));
                } else {
                    gone_base = Some(Upstream {
                        remote_name: remote.to_owned(),
                        branch_name: merge.to_owned(),
                        upstream_ref,
                    });
                }
            }
            let fallback = gone_upstream.as_ref().map(|(remote, _)| remote.as_str());
            let Some(remote_name) = self.push_remote_name(cwd, branch, fallback, cancel).await?
            else {
                return Ok(None);
            };
            // A gone local upstream still gets the full local name, as below.
            let branch_name = match &gone_upstream {
                Some((_, name)) => name.clone(),
                None if configured.as_deref() == Some(".") => branch.to_owned(),
                None => publish_branch_name(branch, &remote_name).to_owned(),
            };
            return Ok(Some(Destination {
                remote_name,
                branch_name,
                publishes: true,
                upstream: gone_base,
                push_remote: None,
            }));
        };

        if self
            .config_value(cwd, &remote_key, cancel)
            .await?
            .as_deref()
            == Some(".")
        {
            // A local upstream is a base; publish under the full local name so `origin/main` never
            // lands on remote `main`.
            let remote_name = or_nothing(self.push_remote_name(cwd, branch, None, cancel).await)?;
            return Ok(remote_name.map(|remote_name| Destination {
                remote_name,
                branch_name: branch.to_owned(),
                publishes: true,
                upstream: Some(Upstream {
                    remote_name: ".".to_owned(),
                    branch_name: upstream_ref.clone(),
                    upstream_ref,
                }),
                push_remote: None,
            }));
        }

        let remotes = Call::new("GitVcsDriver.listRemoteNames", cwd, ["remote"]);
        let remotes = or_nothing(self.stdout(remotes, cancel).await.map(Some))?.unwrap_or_default();
        let mut names = remote_names(&remotes);
        names.sort_by_key(|name| std::cmp::Reverse(crate::text::utf16_len(name)));
        let Some(upstream) = parse_upstream(&upstream_ref, &names) else {
            return Ok(None);
        };
        if is_alias_of_upstream_head(branch, &upstream.branch_name, &upstream.upstream_ref) {
            // A fork workflow pushes to the configured push remote and keeps the upstream for
            // pulls, as plain `git push` does.
            let configured = or_nothing(self.configured_push_remote(cwd, branch, cancel).await)?;
            let push_remote = configured.filter(|remote| *remote != upstream.remote_name);
            return Ok(Some(Destination {
                remote_name: push_remote
                    .clone()
                    .unwrap_or_else(|| upstream.remote_name.clone()),
                branch_name: upstream.branch_name.clone(),
                publishes: false,
                upstream: Some(upstream),
                push_remote,
            }));
        }
        let remote_name = or_nothing(self.push_remote_name(cwd, branch, None, cancel).await)?
            .unwrap_or_else(|| upstream.remote_name.clone());
        Ok(Some(Destination {
            branch_name: publish_branch_name(branch, &remote_name).to_owned(),
            remote_name,
            publishes: true,
            upstream: Some(upstream),
            push_remote: None,
        }))
    }

    async fn current_upstream_ref(
        &self,
        cwd: &Path,
        branch: &str,
        cancel: &CancellationToken,
    ) -> Result<Option<String>, DriverError> {
        let spec = format!("{branch}@{{upstream}}");
        let call = Call::new(
            "GitVcsDriver.resolveCurrentUpstream",
            cwd,
            ["rev-parse", "--symbolic-full-name", &spec],
        )
        .allow_failure();
        let Some(output) = or_nothing(self.run(call, cancel).await.map(Some))? else {
            return Ok(None);
        };
        let line = trim_ascii(&output.stdout);
        let name = line
            .strip_prefix("refs/remotes/")
            .or_else(|| line.strip_prefix("refs/heads/"))
            .unwrap_or(line);
        Ok((!name.is_empty() && name != spec).then(|| name.to_owned()))
    }

    async fn allowed_stdout(
        &self,
        operation: &'static str,
        cwd: &Path,
        args: &[&str],
        cancel: &CancellationToken,
    ) -> Result<Output, DriverError> {
        let call = Call::new(operation, cwd, args).allow_failure();
        self.run(call, cancel).await
    }

    /// A git config value, trimmed; `None` when unset or empty.
    pub(crate) async fn config_value(
        &self,
        cwd: &Path,
        key: &str,
        cancel: &CancellationToken,
    ) -> Result<Option<String>, DriverError> {
        let output = self
            .allowed_stdout(
                "GitVcsDriver.readConfigValue",
                cwd,
                &["config", "--get", key],
                cancel,
            )
            .await?;
        let value = trim_ascii(&output.stdout);
        Ok((!value.is_empty()).then(|| value.to_owned()))
    }

    async fn branch_base(
        &self,
        cwd: &Path,
        branch: &str,
        cancel: &CancellationToken,
    ) -> Result<Option<String>, DriverError> {
        let base = self
            .config_value(cwd, &format!("branch.{branch}.vanish-merge-base"), cancel)
            .await?;
        if base.is_some() {
            return Ok(base);
        }
        self.config_value(cwd, &format!("branch.{branch}.gh-merge-base"), cancel)
            .await
    }

    /// Writes a config value, waiting out another process that holds `.git/config.lock`.
    async fn write_config(
        &self,
        cwd: &Path,
        key: &str,
        value: &str,
        cancel: &CancellationToken,
    ) -> Result<(), DriverError> {
        let call =
            Call::new("GitVcsDriver.writeConfigValue", cwd, ["config", key, value]).english();
        let mut retries = CONFIG_LOCK_RETRIES;
        loop {
            match self.run(call.clone(), cancel).await {
                Ok(_) => return Ok(()),
                Err(error)
                    if retries > 0
                        && error.command_error().is_some_and(|error| {
                            error.reason == Some(GitFailureReason::ConfigLocked)
                        }) =>
                {
                    retries -= 1;
                    tokio::time::sleep(CONFIG_LOCK_DELAY).await;
                }
                Err(error) => return Err(error),
            }
        }
    }

    /// `push -u` exits 0 without the upstream when another writer holds the config lock, so it is
    /// recorded here. `false` when the push landed but this did not.
    async fn record_pushed_upstream(
        &self,
        cwd: &Path,
        branch: &str,
        remote: &str,
        published: &str,
        cancel: &CancellationToken,
    ) -> Result<bool, DriverError> {
        let record = async {
            // Without a prior upstream git ignores a merge ref with no remote, so losing the
            // second write leaves none rather than a wrong one.
            let merge = format!("refs/heads/{published}");
            self.write_config(cwd, &format!("branch.{branch}.merge"), &merge, cancel)
                .await?;
            self.write_config(cwd, &format!("branch.{branch}.remote"), remote, cancel)
                .await?;
            // Matches what `push -u` sets for a remote upstream.
            let rebase = self
                .config_value(cwd, "branch.autoSetupRebase", cancel)
                .await?;
            if matches!(rebase.as_deref(), Some("always" | "remote")) {
                self.write_config(cwd, &format!("branch.{branch}.rebase"), "true", cancel)
                    .await?;
            }
            Ok::<_, DriverError>(true)
        };
        match record.await {
            Ok(recorded) => Ok(recorded),
            Err(DriverError::Cancelled) => Err(DriverError::Cancelled),
            Err(error) => {
                tracing::warn!(%error, "pushed, but could not record the branch upstream");
                Ok(false)
            }
        }
    }

    async fn configured_push_remote(
        &self,
        cwd: &Path,
        branch: &str,
        cancel: &CancellationToken,
    ) -> Result<Option<String>, DriverError> {
        for (operation, key) in [
            (
                "GitVcsDriver.resolvePushRemoteName.branchPushRemote",
                format!("branch.{branch}.pushRemote"),
            ),
            (
                "GitVcsDriver.resolvePushRemoteName.remotePushDefault",
                "remote.pushDefault".to_owned(),
            ),
        ] {
            let output = self
                .allowed_stdout(operation, cwd, &["config", "--get", &key], cancel)
                .await?;
            let remote = trim_ascii(&output.stdout);
            if !remote.is_empty() {
                return Ok(Some(remote.to_owned()));
            }
        }
        Ok(None)
    }

    async fn push_remote_name(
        &self,
        cwd: &Path,
        branch: &str,
        fallback: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<Option<String>, DriverError> {
        if let Some(remote) = self.configured_push_remote(cwd, branch, cancel).await? {
            return Ok(Some(remote));
        }
        if let Some(remote) = fallback {
            return Ok(Some(remote.to_owned()));
        }
        or_nothing(self.primary_remote_name(cwd, cancel).await)
    }

    /// Only reached without an explicit primary.
    async fn primary_remote_name(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<Option<String>, DriverError> {
        let call = Call::new("GitVcsDriver.listRemoteNames", cwd, ["remote"]);
        let remotes = self.stdout(call, cancel).await?;
        Ok(crate::homes::default_remote(remote_names(&remotes).into_iter()).map(str::to_owned))
    }

    async fn remote_ref_contains(
        &self,
        cwd: &Path,
        remote_ref: &str,
        head: &str,
        cancel: &CancellationToken,
    ) -> Result<bool, DriverError> {
        let remote_ref = format!("refs/remotes/{remote_ref}");
        let output = self
            .allowed_stdout(
                "GitVcsDriver.pushCurrentBranch.publishContainsHead",
                cwd,
                &["merge-base", "--is-ancestor", head, &remote_ref],
                cancel,
            )
            .await;
        Ok(or_nothing(output.map(Some))?.is_some_and(|output| output.exit_code == 0))
    }

    async fn fetch_tracking_branch(
        &self,
        cwd: &Path,
        remote: &str,
        branch: &str,
        cancel: &CancellationToken,
    ) -> Result<bool, DriverError> {
        let refspec = format!("+refs/heads/{branch}:refs/remotes/{remote}/{branch}");
        let call = Call::new(
            "GitVcsDriver.fetchRemoteTrackingBranch",
            cwd,
            ["fetch", "--quiet", "--no-tags", "--", remote, &refspec],
        )
        .english()
        .timeout(Some(NETWORK_TIMEOUT))
        .allow_failure();
        let output = self.run(call, cancel).await;
        Ok(or_nothing(output.map(Some))?.is_some_and(|output| output.exit_code == 0))
    }

    /// The status fetch does not prune, so a tracking ref outlives a branch deleted elsewhere.
    /// `ls-remote --exit-code` exits 2 only when the remote answers and has no such branch.
    async fn remote_branch_gone(
        &self,
        cwd: &Path,
        remote: &str,
        branch: &str,
        cancel: &CancellationToken,
    ) -> Result<bool, DriverError> {
        let full = format!("refs/heads/{branch}");
        let call = Call::new(
            "GitVcsDriver.pushCurrentBranch.remoteBranchGone",
            cwd,
            ["ls-remote", "--exit-code", "--heads", "--", remote, &full],
        )
        .english()
        .timeout(Some(NETWORK_TIMEOUT))
        .allow_failure();
        let Some(output) = or_nothing(self.run(call, cancel).await.map(Some))? else {
            return Ok(false);
        };
        // The pattern also matches a longer ref that ends with it.
        let suffix = format!("\t{full}");
        Ok(output.exit_code == 2
            || (output.exit_code == 0
                && !output.stdout_truncated
                && !output
                    .stdout
                    .split('\n')
                    .any(|line| line.ends_with(&suffix))))
    }

    /// A fetch reads only the remote's first url, while a push writes every push URL. A fetched ref
    /// is evidence of the push destination only when those are the same one.
    async fn pushes_only_to_fetch_url(
        &self,
        cwd: &Path,
        remote: &str,
        cancel: &CancellationToken,
    ) -> Result<bool, DriverError> {
        let fetch = Call::new(
            "GitVcsDriver.pushesOnlyToFetchUrl.fetchUrl",
            cwd,
            ["remote", "get-url", "--", remote],
        );
        let push = Call::new(
            "GitVcsDriver.pushesOnlyToFetchUrl.pushUrls",
            cwd,
            ["remote", "get-url", "--push", "--all", "--", remote],
        );
        let (fetch, push) = tokio::join!(self.stdout(fetch, cancel), self.stdout(push, cancel));
        let (Some(fetch), Some(push)) = (or_nothing(fetch.map(Some))?, or_nothing(push.map(Some))?)
        else {
            return Ok(false);
        };
        // Whitespace in URLs is kept, and an ambiguous multiline fetch URL is refused.
        Ok(fetch
            .strip_suffix('\n')
            .is_some_and(|url| !url.contains('\n'))
            && push == fetch)
    }
}

/// A failed read counts as no answer; a cancelled one still cancels.
fn or_nothing<T>(result: Result<Option<T>, DriverError>) -> Result<Option<T>, DriverError> {
    match result {
        Err(DriverError::Cancelled) => Err(DriverError::Cancelled),
        other => Ok(other.unwrap_or(None)),
    }
}

/// The branch name of a full `refs/heads/` ref.
pub(crate) fn branch_from_head_ref(value: &str) -> Option<&str> {
    trim_ascii(value)
        .strip_prefix("refs/heads/")
        .filter(|name| !name.is_empty())
}

fn remote_names(stdout: &str) -> Vec<&str> {
    stdout
        .split('\n')
        .map(trim_ascii)
        .filter(|name| !name.is_empty())
        .collect()
}

/// Only the destination remote's prefix is dropped; `alice/fix` pushed to origin keeps its name.
fn publish_branch_name<'a>(branch: &'a str, remote: &str) -> &'a str {
    trim_ascii(branch)
        .strip_prefix(remote)
        .and_then(|rest| rest.strip_prefix('/'))
        .filter(|rest| !rest.is_empty())
        .unwrap_or(branch)
}

/// Differently named upstreams are bases, not publish targets.
fn is_alias_of_upstream_head(branch: &str, upstream_branch: &str, upstream_ref: &str) -> bool {
    branch == upstream_branch
        || (branch
            .strip_suffix(upstream_branch)
            .is_some_and(|rest| rest.ends_with('/'))
            && upstream_ref
                .strip_suffix(branch)
                .is_some_and(|rest| rest.ends_with('/')))
}

/// Splits `remote/branch` by the longest known remote, else at the first separator.
/// `longest_first` is ordered by length.
fn parse_upstream(upstream_ref: &str, longest_first: &[&str]) -> Option<Upstream> {
    let trimmed = trim_ascii(upstream_ref);
    for remote in longest_first {
        let Some(branch) = trimmed
            .strip_prefix(remote)
            .and_then(|rest| rest.strip_prefix('/'))
        else {
            continue;
        };
        if branch.is_empty() {
            break;
        }
        return Some(Upstream {
            upstream_ref: upstream_ref.to_owned(),
            remote_name: (*remote).to_owned(),
            branch_name: branch.to_owned(),
        });
    }
    let (remote, branch) = upstream_ref.split_once('/')?;
    (!remote.is_empty() && !branch.is_empty()).then(|| Upstream {
        upstream_ref: upstream_ref.to_owned(),
        remote_name: remote.to_owned(),
        branch_name: branch.to_owned(),
    })
}
