//! GitHub's pull request stacks: linking a chain, merging it and rebasing it.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::time::Duration;

use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use vanish_git::{Git, GitCommand};

use super::api::{PullApi, Target, encode};
use super::decode;
use crate::api::{Method, Rest};
use crate::error::{Error, Result};
use crate::model::*;
use crate::value::*;

const MAX_LAYERS: usize = 30;
const MERGE_DEADLINE: Duration = Duration::from_secs(5 * 60);

fn changed(completed: usize, number: u64) -> Error {
    Error::refused(
        "GitHubStackChangedError",
        if completed > 0 {
            format!(
                "The stack changed at PR #{number} after {completed} layers. Earlier updates remain on GitHub. Refresh it before trying again."
            )
        } else {
            "The stack changed. Refresh it before trying again.".to_owned()
        },
    )
}

fn unsupported() -> Error {
    Error::refused(
        "GitHubStackUnsupportedError",
        "This operation is not supported for this stack.",
    )
}

fn unreadable() -> Error {
    Error::refused(
        "GitHubStackResponseInvalidError",
        "GitHub returned an unreadable stack operation response.",
    )
}

/// One open layer to rebase, lowest first.
#[derive(Debug, Clone)]
pub struct CascadeLayer {
    pub number: u64,
    pub head_branch: String,
    pub head_sha: String,
}

impl PullApi {
    /// The stack of a pull request, creating or extending one from its chain of base branches.
    pub async fn link_stack(&self, t: &Target) -> Result<Option<Stack>> {
        let operation = "linkPullRequestStack";
        let (owner, _) = t.owner_name();
        let root = format!("repos/{}", t.repository);
        let read = async |path: String| -> Result<Value> {
            self.github()
                .rest(Rest::get(&t.host, operation, path))
                .await?
                .json(operation)
        };
        let post = async |path: String, body: Value| -> Result<Stack> {
            let mut rest = Rest::send(&t.host, operation, Method::Post, path).body(body);
            rest.allow_reserve = true;
            let response: Value = self.github().rest(rest).await?.json(operation)?;
            decode::stack(&Value::Array(vec![response])).ok_or_else(unreadable)
        };
        let stack_of = async |number: u64| -> Result<Option<Stack>> {
            Ok(decode::stack(
                &read(format!("{root}/stacks?pull_request={number}")).await?,
            ))
        };
        let link = async {
            if let Some(own) = stack_of(t.number).await? {
                return Ok(Some(own));
            }
            let mut current = read(format!("{root}/pulls/{}", t.number)).await?;
            let mut above = vec![t.number];
            let top_first = |above: &[u64]| above.iter().rev().copied().collect::<Vec<_>>();
            loop {
                let base = current.pointer("/base/ref").and_then(Value::as_str);
                let default = current
                    .pointer("/base/repo/default_branch")
                    .and_then(Value::as_str);
                let (Some(base), Some(default)) = (base, default) else {
                    return Err(unreadable());
                };
                if base == default {
                    break;
                }
                let head = encode(&format!("{owner}:{base}"));
                let found = read(format!("{root}/pulls?state=open&head={head}&per_page=1")).await?;
                let Some(below) = found.as_array().and_then(|found| found.first()) else {
                    break;
                };
                let below_number = count(below, "number");
                if let Some(stack) = stack_of(below_number).await? {
                    let top = stack.layers.last().map(|layer| layer.number);
                    if top != Some(below_number) {
                        return Err(Error::refused(
                            "GitHubStackBranchedError",
                            format!(
                                "PR #{below_number} already has PR #{} above it in stack #{}, so PR #{} cannot join that stack.",
                                top.unwrap_or(t.number),
                                stack.number,
                                t.number
                            ),
                        ));
                    }
                    let body = json!({ "pull_requests": top_first(&above) });
                    return post(format!("{root}/stacks/{}/add", stack.number), body)
                        .await
                        .map(Some);
                }
                if above.len() == MAX_LAYERS {
                    return Err(Error::refused(
                        "GitHubStackTooTallError",
                        format!(
                            "PR #{} sits on more than {MAX_LAYERS} open PRs, so it was not stacked.",
                            t.number
                        ),
                    ));
                }
                above.push(below_number);
                current = below.clone();
            }
            if above.len() < 2 {
                return Ok(None);
            }
            let body = json!({ "pull_requests": top_first(&above) });
            post(format!("{root}/stacks"), body).await.map(Some)
        };
        match link.await {
            Ok(stack) => Ok(stack.map(|mut stack| {
                stack.url = format!("https://{}/{}/stack/{}", t.host, t.repository, stack.number);
                stack
            })),
            Err(Error::NotFound { .. }) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Merges or rebases a stack. For `enable-auto-merge` it only checks and answers the method,
    /// which the caller applies.
    pub(crate) async fn stack_action(
        &self,
        t: &Target,
        action: Action,
        stack_number: u64,
        expected: &[StackHead],
        requested_method: Option<MergeMethod>,
        git: &Git,
    ) -> Result<Option<MergeMethod>> {
        let operation = "runGitHubStackAction";
        if !matches!(
            action,
            Action::Merge | Action::UpdateBranch | Action::EnableAutoMerge
        ) {
            return Err(unsupported());
        }
        let root = format!("repos/{}", t.repository);
        let listed: Value = self
            .github()
            .rest(Rest::get(
                &t.host,
                operation,
                format!("{root}/stacks?pull_request={}", t.number),
            ))
            .await?
            .json(operation)?;
        let stack = decode::stack(&listed)
            .filter(|stack| stack.number == stack_number)
            .ok_or_else(|| changed(0, t.number))?;
        let update = action == Action::UpdateBranch;
        let index = stack
            .layers
            .iter()
            .position(|layer| layer.number == t.number)
            .filter(|index| !update || *index == stack.layers.len() - 1)
            .ok_or_else(|| changed(0, t.number))?;
        let target = &stack.layers[index];
        let affected = if update {
            &stack.layers[..]
        } else {
            &stack.layers[..=index]
        };
        let open: Vec<&StackLayer> = affected
            .iter()
            .filter(|layer| layer.state != State::Merged)
            .collect();
        if !update && target.state != State::Open {
            return Err(unsupported());
        }
        let numbers: HashSet<u64> = expected.iter().map(|layer| layer.number).collect();
        let as_expected = expected.len() == open.len()
            && numbers.len() == open.len()
            && open.iter().all(|layer| {
                layer.head_sha.as_deref().is_some_and(|sha| {
                    expected
                        .iter()
                        .any(|e| e.number == layer.number && e.head_sha == sha)
                })
            });
        if !as_expected {
            return Err(changed(0, t.number));
        }
        if open.is_empty() || open.iter().any(|layer| layer.state != State::Open) {
            return Err(unsupported());
        }
        if update {
            self.require_stack_access(t, &open).await?;
            let merged_head = stack
                .layers
                .iter()
                .position(|layer| layer.number == open[0].number)
                .and_then(|at| at.checked_sub(1))
                .and_then(|at| stack.layers[at].head_sha.clone());
            let layers: Vec<CascadeLayer> = open
                .iter()
                .map(|layer| CascadeLayer {
                    number: layer.number,
                    head_branch: layer.head_branch.clone(),
                    head_sha: layer.head_sha.clone().unwrap_or_default(),
                })
                .collect();
            let remote = format!(
                "https://{}/{}.git",
                t.host.trim().to_ascii_lowercase(),
                t.repository
            );
            self.cascade_rebase(
                git,
                &t.host,
                &remote,
                &stack.base,
                &layers,
                merged_head.as_deref(),
            )
            .await?;
            return Ok(None);
        }
        if open.iter().any(|layer| layer.is_draft == Some(true)) {
            return Err(unsupported());
        }
        let capabilities = self
            .branch_merge_capabilities(t, "runPullRequestAction", &stack.base, None)
            .await?;
        let method = super::actions::merge_method(&stack.base, &capabilities, requested_method)?;
        if action == Action::EnableAutoMerge {
            return Ok(Some(method));
        }
        let endpoint = format!("{root}/pulls/{}/merge-async", t.number);
        let body = json!({ "merge_method": method.name(), "merge_action": "default", "sha": target.head_sha });
        let mut result: Value = self
            .github()
            .rest(Rest::send(&t.host, operation, Method::Put, endpoint.clone()).body(body))
            .await?
            .json(operation)?;
        let deadline = tokio::time::Instant::now() + MERGE_DEADLINE;
        let mut wait = 1;
        while text(&result, "status") == "pending" && tokio::time::Instant::now() < deadline {
            let uuid = result
                .pointer("/details/uuid")
                .and_then(Value::as_str)
                .ok_or_else(unreadable)?
                .to_owned();
            tokio::time::sleep(Duration::from_secs(wait)).await;
            wait = (wait * 2).min(10);
            result = self
                .github()
                .rest(Rest::get(
                    &t.host,
                    operation,
                    format!("{endpoint}/{}", encode(&uuid)),
                ))
                .await?
                .json(operation)?;
        }
        match text(&result, "status") {
            "merged" | "enqueued" => Ok(Some(method)),
            "pending" => Err(Error::refused(
                "GitHubStackMergePendingError",
                "The merge is still running on GitHub. Check its status there before submitting another request.",
            )),
            "failed" => Err(Error::refused(
                "GitHubStackMergeRejectedError",
                "GitHub refused the stack merge. Check the stack's branch rules and merge requirements.",
            )),
            _ => Err(unreadable()),
        }
    }

    async fn require_stack_access(&self, t: &Target, open: &[&StackLayer]) -> Result<()> {
        let inputs: Vec<_> = open
            .iter()
            .map(|layer| {
                let (owner, name) = t.owner_name();
                let mut input = serde_json::Map::new();
                input.insert("owner".into(), owner.into());
                input.insert("name".into(), name.into());
                input.insert("number".into(), layer.number.into());
                input
            })
            .collect();
        let results = crate::api::interactive(self.github().query_batch(
            &t.host,
            "runGitHubStackAction",
            "PullRequestBranchAccess",
            &inputs,
            open.len(),
        ))
        .await;
        for result in results {
            let data = result?;
            let writable = data.pointer("/repository/pullRequest").is_some_and(|pr| {
                pr.get("headRepository")
                    .is_some_and(|head| flag(pr, "maintainerCanModify") || decode::can_write(head))
            });
            if !writable {
                return Err(Error::refused(
                    "GitHubStackPermissionError",
                    "You cannot update every branch in this stack. Check write access and fork maintainer permissions before retrying.",
                ));
            }
        }
        Ok(())
    }

    /// Rebases each layer onto the one below in a scratch repository and pushes it with a lease.
    /// git asks `gh` for the credential, so no token passes through here.
    pub async fn cascade_rebase(
        &self,
        git: &Git,
        host: &str,
        remote: &str,
        base: &str,
        layers: &[CascadeLayer],
        merged_head_sha: Option<&str>,
    ) -> Result<usize> {
        let Some(first) = layers.first() else {
            return Ok(0);
        };
        let stopped = |step: &str, number: u64, completed: usize| {
            Error::refused(
                "GitHubStackRebaseFailedError",
                format!(
                    "Stack rebase stopped at PR #{number} while {step}. {completed} layers were rebased."
                ),
            )
        };
        let directory = tempfile::Builder::new()
            .prefix("t3-stack-rebase-")
            .tempdir()
            .map_err(|_| stopped("preparing", first.number, 0))?;
        let helper = format!(
            "!'{}' auth git-credential",
            self.github().gh().program().replace('\\', "/")
        );
        let key = format!("credential.https://{host}.helper");
        let env = git.config_env(
            &[],
            &[
                // An empty helper drops the ones configured before it.
                (key.as_str(), OsStr::new("")),
                (key.as_str(), OsStr::new(&helper)),
                ("user.name", OsStr::new("T3 Code")),
                ("user.email", OsStr::new("noreply@t3.codes")),
                ("commit.gpgsign", OsStr::new("false")),
            ],
        );
        let cancel = CancellationToken::new();
        let run = async |args: &[&str]| {
            let command = GitCommand::new("cascadeRebaseStack", directory.path())
                .args(args)
                .env("GIT_TERMINAL_PROMPT", "0")
                .envs(&env)
                .timeout(Duration::from_secs(120))
                .allow_failure();
            git.run(command, &cancel).await
        };
        macro_rules! step {
            ($args:expr, $step:expr, $number:expr, $completed:expr) => {
                match run($args).await {
                    Ok(output) if output.exit_code == 0 => output,
                    _ => return Err(stopped($step, $number, $completed)),
                }
            };
        }
        step!(&["init", "--quiet"], "preparing", first.number, 0);
        step!(
            &["remote", "add", "origin", remote],
            "preparing",
            first.number,
            0
        );
        let mut fetch = vec![
            "fetch".to_owned(),
            "--quiet".into(),
            "--no-tags".into(),
            "origin".into(),
        ];
        fetch.extend(
            std::iter::once(base)
                .chain(layers.iter().map(|layer| layer.head_branch.as_str()))
                .map(|branch| format!("+refs/heads/{branch}:refs/remotes/origin/{branch}")),
        );
        let fetch: Vec<&str> = fetch.iter().map(String::as_str).collect();
        step!(&fetch, "fetching", first.number, 0);
        let mut parent_old = format!("origin/{base}");
        let mut parent_new = parent_old.clone();
        let mut merged_parent = None;
        if let Some(merged) = merged_head_sha
            && run(&["merge-base", "--is-ancestor", merged, &first.head_sha])
                .await
                .map_err(|_| stopped("reading the fork point", first.number, 0))?
                .exit_code
                == 0
        {
            merged_parent = Some(merged.to_owned());
        }
        for (index, layer) in layers.iter().enumerate() {
            let number = layer.number;
            let upstream = match (index, &merged_parent) {
                (0, Some(merged)) => merged.clone(),
                (0, None) => step!(
                    &["merge-base", &parent_old, &layer.head_sha],
                    "reading the fork point",
                    number,
                    index
                )
                .stdout
                .trim()
                .to_owned(),
                _ => parent_old.clone(),
            };
            step!(
                &["checkout", "--quiet", "--detach", &layer.head_sha],
                "checking out",
                number,
                index
            );
            let rebase = run(&["rebase", "--quiet", "--onto", &parent_new, &upstream])
                .await
                .map_err(|_| stopped("rebasing", number, index))?;
            if rebase.exit_code != 0 {
                let conflicted = run(&["ls-files", "--unmerged"])
                    .await
                    .is_ok_and(|output| !output.stdout.trim().is_empty());
                let _ = run(&["rebase", "--abort"]).await;
                return Err(if conflicted {
                    Error::refused(
                        "GitHubStackRebaseFailedError",
                        format!(
                            "PR #{number} conflicts with the layer below it. {index} layers were rebased; resolve #{number} with `gh stack rebase` and push."
                        ),
                    )
                } else {
                    stopped("rebasing", number, index)
                });
            }
            let rebased = step!(&["rev-parse", "HEAD"], "rebasing", number, index)
                .stdout
                .trim()
                .to_owned();
            if rebased != layer.head_sha {
                let lease = format!(
                    "--force-with-lease=refs/heads/{}:{}",
                    layer.head_branch, layer.head_sha
                );
                let refspec = format!("{rebased}:refs/heads/{}", layer.head_branch);
                step!(
                    &["push", "--quiet", &lease, "origin", &refspec],
                    "pushing",
                    number,
                    index
                );
            }
            parent_old.clone_from(&layer.head_sha);
            parent_new = rebased;
        }
        Ok(layers.len())
    }
}
