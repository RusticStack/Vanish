//! How the checked-out branch stands against its upstream and the default branch.

use std::path::Path;

use tokio_util::sync::CancellationToken;

use super::exec::{self, Call, trim_ascii};
use super::local::is_default_name;
use super::types::{RemoteDetails, RemoteOptions};
use super::{Status, branch_of_head_ref};
use crate::error::GitCommandError;

/// The remote and branch of `<remote>/<branch>`; remote names may hold a slash.
fn split_upstream(upstream: &str, remotes: &[String]) -> Option<String> {
    let mut remotes: Vec<&String> = remotes.iter().collect();
    remotes.sort_by_key(|name| std::cmp::Reverse(name.len()));
    let known = remotes.iter().find_map(|remote| {
        let branch = trim_ascii(upstream.strip_prefix(remote.as_str())?.strip_prefix('/')?);
        (!branch.is_empty()).then(|| format!("{remote}/{branch}"))
    });
    known.or_else(|| {
        let (remote, branch) = upstream.split_once('/')?;
        let (remote, branch) = (trim_ascii(remote), trim_ascii(branch));
        (!remote.is_empty() && !branch.is_empty()).then(|| format!("{remote}/{branch}"))
    })
}

impl Status {
    /// Fetches the upstream when it is old; a failure leaves the last fetched refs.
    pub async fn refresh_upstream(
        &self,
        cwd: &Path,
        await_fetch: bool,
        cancel: &CancellationToken,
    ) {
        if let Err(error) = self
            .refresh_upstream_if_stale(cwd, None, None, await_fetch, cancel)
            .await
        {
            tracing::debug!(%error, "could not refresh the upstream");
        }
    }

    async fn upstream_only(
        &self,
        cwd: &Path,
        branch: Option<&str>,
        selected: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<Option<String>, GitCommandError> {
        let spec = format!("{}@{{upstream}}", branch.unwrap_or_default());
        let output = Call::new(
            "GitVcsDriver.resolveCurrentUpstream",
            cwd,
            ["rev-parse", "--symbolic-full-name", &spec],
        )
        .tracking(branch, selected)
        .allow_failure()
        .run(self.git(), cancel)
        .await?;
        let line = trim_ascii(output.stdout.split('\n').next().unwrap_or_default());
        Ok((!line.is_empty() && line != spec)
            .then(|| {
                line.strip_prefix("refs/remotes/")
                    .or_else(|| line.strip_prefix("refs/heads/"))
                    .unwrap_or(line)
            })
            .filter(|name| !name.is_empty())
            .map(str::to_owned))
    }

    /// The remote half of the status.
    ///
    /// # Errors
    /// If git fails, or `require_divergence` is set and the upstream cannot be compared.
    pub async fn remote_details(
        &self,
        cwd: &Path,
        options: &RemoteOptions,
        cancel: &CancellationToken,
    ) -> Result<RemoteDetails, GitCommandError> {
        // Boxed, as the layers above would otherwise carry this large future on the stack.
        Box::pin(self.read_remote_details(cwd, options, cancel)).await
    }

    async fn read_remote_details(
        &self,
        cwd: &Path,
        options: &RemoteOptions,
        cancel: &CancellationToken,
    ) -> Result<RemoteDetails, GitCommandError> {
        let include_of_default = !options.without_ahead_of_default;
        let require = options.require_divergence;
        // A checkout can change during a fetch. Read the branch after it for push decisions.
        if require && !options.without_refresh {
            self.refresh_upstream(cwd, options.await_fetch, cancel)
                .await;
        }
        let lookup = Call::new(
            "GitVcsDriver.statusDetailsRemote.branch",
            cwd,
            ["rev-parse", "--symbolic-full-name", "HEAD"],
        )
        .allow_failure();
        let mut lookup_failed = lookup.error("Git branch lookup failed.");
        let git_config_unset = self.git().environment(&[], "GIT_CONFIG").is_none();
        let cached_layout = self.inner.layouts.peek(&super::cache_path(cwd)).flatten();
        let cached_default = cached_layout
            .as_ref()
            .and_then(|l| self.inner.default_branches.peek(&l.common_dir));
        let (result, origin_default_res, config_res, has_remote_res) = tokio::join!(
            lookup.run(self.git(), cancel),
            async {
                if cached_default.is_some() {
                    Ok(None)
                } else {
                    self.resolve_default_branch(cwd, "origin", &[], cancel)
                        .await
                }
            },
            async {
                if !git_config_unset || (!include_of_default && !require) {
                    return None;
                }
                Call::new(
                    "GitVcsDriver.readBaseBranchInputsStamp",
                    cwd,
                    ["config", "--list", "-z"],
                )
                .allow_failure()
                .max_output(super::local::METADATA_MAX_OUTPUT_BYTES)
                .run(self.git(), cancel)
                .await
                .ok()
                .filter(|c| c.exit_code == 0)
                .map(|c| c.stdout)
            },
            async {
                let common = cached_layout.as_ref().map(|l| &l.common_dir)?;
                self.cached_remote_exists(common, cancel).await.ok()
            },
        );
        let result = match result {
            Ok(result) => result,
            Err(_) if !cwd.is_dir() => return Ok(RemoteDetails::default()),
            Err(error) => return Err(error),
        };
        let (branch, head_ref) = if result.exit_code == 0 {
            (
                branch_of_head_ref(&result.stdout),
                trim_ascii(&result.stdout).to_owned(),
            )
        } else {
            if exec::is_non_repository_stderr(&result.stderr) {
                return Ok(RemoteDetails::default());
            }
            if !exec::is_unborn_head_stderr(&result.stderr) {
                lookup_failed.exit_code = Some(result.exit_code);
                lookup_failed.stdout_length = Some(exec::utf16_len(&result.stdout));
                lookup_failed.stderr_length = Some(exec::utf16_len(&result.stderr));
                return Err(lookup_failed);
            }
            let symbolic = Call::new(
                "GitVcsDriver.statusDetailsRemote.unbornBranch",
                cwd,
                ["symbolic-ref", "--quiet", "HEAD"],
            )
            .stdout(self.git(), cancel)
            .await?;
            // An unborn branch has no ref, so for-each-ref cannot report its upstream.
            (branch_of_head_ref(&symbolic), String::new())
        };
        let origin_default = origin_default_res.ok();
        let selected = self
            .selected_primary(cwd, config_res.as_deref(), cancel)
            .await?;
        let mut upstream_remote = None;
        if !require && !options.without_refresh {
            // A detached HEAD prints `HEAD`, which has no upstream to refresh.
            let known = if head_ref.starts_with("refs/") {
                head_ref.as_str()
            } else {
                ""
            };
            match self
                .refresh_upstream_if_stale(
                    cwd,
                    Some(known),
                    Some(selected.as_deref()),
                    options.await_fetch,
                    cancel,
                )
                .await
            {
                Ok(remote) => upstream_remote = remote,
                Err(error) => tracing::debug!(%error, "could not refresh the upstream"),
            }
        }
        // Name the branch read above, so a checkout that moves meanwhile cannot swap in another
        // branch's upstream or divergence.
        let status_branch = branch
            .as_deref()
            .filter(|_| head_ref.starts_with("refs/heads/"));
        let known_inputs = if include_of_default || require {
            self.base_inputs_with(cwd, None, config_res.as_deref(), cancel)
                .await
        } else {
            None
        };
        let spec_base = (include_of_default || require)
            .then(|| {
                let (b, inputs) = (branch.as_deref()?, known_inputs.as_deref()?);
                self.peek_base(cwd, b, false, inputs).flatten()
            })
            .flatten();
        // `%(upstream:remotename)` is empty exactly when `@{upstream}` does not resolve.
        let (upstream_res, spec_ahead) = tokio::join!(
            async {
                if upstream_remote.as_deref() == Some("") {
                    Ok(None)
                } else {
                    self.upstream_only(cwd, status_branch, selected.as_deref(), cancel)
                        .await
                }
            },
            async {
                let base = spec_base.as_ref()?;
                let head = if status_branch.is_some() {
                    head_ref.as_str()
                } else {
                    "HEAD"
                };
                let range = format!("{}..{head}", base.comparison_ref);
                let output = Call::new(
                    "GitVcsDriver.computeAheadCountAgainstBase",
                    cwd,
                    ["rev-list", "--count", "--end-of-options", &range],
                )
                .allow_failure()
                .run(self.git(), cancel)
                .await
                .ok()?;
                let count = if output.exit_code == 0 {
                    output.stdout.trim().parse().unwrap_or(0)
                } else {
                    0
                };
                Some((base.comparison_ref.as_str(), count))
            },
        );
        let mut upstream = upstream_res?;
        // Trimming a remote that starts with Unicode whitespace can leave a leading slash.
        if let Some(name) = upstream.as_deref().filter(|name| name.starts_with('/')) {
            let remotes = self
                .remote_names(cwd, &[], cancel)
                .await
                .unwrap_or_default();
            upstream = split_upstream(name, &remotes);
        }

        let (mut ahead, mut behind) = (0, 0);
        if let Some(upstream) = &upstream {
            let range = status_branch.map_or_else(
                || "HEAD...@{upstream}".to_owned(),
                |branch| format!("{head_ref}...{branch}@{{upstream}}"),
            );
            let divergence = Call::new(
                "GitVcsDriver.statusDetailsRemote.divergence",
                cwd,
                ["rev-list", "--left-right", "--count", &range],
            )
            .tracking(status_branch, selected.as_deref())
            .allow_failure()
            .run(self.git(), cancel)
            .await?;
            let mut counts = divergence.stdout.split_whitespace().map(str::parse::<u64>);
            match (counts.next(), counts.next(), counts.next()) {
                (Some(Ok(left)), Some(Ok(right)), None) if divergence.exit_code == 0 => {
                    (ahead, behind) = (left, right);
                }
                _ if require => {
                    return Err(GitCommandError {
                        operation: "GitVcsDriver.statusDetailsRemote.divergence".to_owned(),
                        command: "git".to_owned(),
                        cwd: cwd.to_string_lossy().into_owned(),
                        argument_count: Some(3),
                        exit_code: Some(divergence.exit_code),
                        stdout_length: Some(exec::utf16_len(&divergence.stdout)),
                        stderr_length: Some(exec::utf16_len(&divergence.stderr)),
                        detail: format!(
                            "Could not compare {} with {upstream}.",
                            branch.as_deref().unwrap_or("HEAD")
                        ),
                        ..GitCommandError::default()
                    });
                }
                _ => {}
            }
        } else if let Some(branch) = &branch
            && (include_of_default || require)
        {
            let head = if status_branch.is_some() {
                head_ref.as_str()
            } else {
                "HEAD"
            };
            // Pushing without an upstream still needs this count to tell whether there is
            // anything to push.
            ahead = self
                .ahead_of_base_with(
                    cwd,
                    branch,
                    head,
                    known_inputs.as_deref(),
                    spec_ahead,
                    cancel,
                )
                .await
                .unwrap_or(0);
        }

        let has_remote = match has_remote_res {
            _ if selected.is_some() => true,
            Some(has_remote) => has_remote,
            None => self.has_any_remote(cwd, cancel).await?,
        };
        let default_branch = if let Some(remote) = &selected {
            self.resolve_default_branch(cwd, remote, &[], cancel)
                .await?
        } else if !has_remote {
            None
        } else if let Some(cached) = cached_default {
            cached
        } else {
            self.primary_default_branch(cwd, &[], origin_default, cancel)
                .await?
        };
        let is_default = is_default_name(branch.as_deref(), default_branch.as_deref());
        let ahead_of_default = match &branch {
            Some(branch) if !is_default && include_of_default => {
                if upstream.is_none() {
                    ahead
                } else {
                    let head = if status_branch.is_some() {
                        head_ref.as_str()
                    } else {
                        "HEAD"
                    };
                    self.ahead_of_base_with(
                        cwd,
                        branch,
                        head,
                        known_inputs.as_deref(),
                        spec_ahead,
                        cancel,
                    )
                    .await
                    .unwrap_or(0)
                }
            }
            _ => 0,
        };
        Ok(RemoteDetails {
            is_repo: true,
            has_primary_remote: has_remote,
            default_branch,
            is_default_branch: is_default,
            branch,
            has_upstream: upstream.is_some(),
            upstream_ref: upstream,
            ahead_count: ahead,
            behind_count: behind,
            ahead_of_default_count: ahead_of_default,
        })
    }
}
