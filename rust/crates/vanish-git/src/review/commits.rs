//! Comparison bases, single commits and the list of a branch's commits.

use std::future::Future;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use tokio_util::sync::CancellationToken;

use super::preview::{Resolved, Reviewer};
use super::types::{BranchCommit, BranchCommitsInput, BranchCommitsResult};
use crate::error::GitCommandError;
use crate::exec::{Call, DriverError, pattern};
use crate::text::{grapheme_prefix, js_trim};

const BRANCH_COMMIT_LIMIT: usize = 100;
const SUBJECT_LIMIT: usize = 300;
const COMMIT_METADATA_MAX_OUTPUT_BYTES: usize = 128 * 1024;

/// What a branch's changes are compared with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComparisonBase {
    /// The name shown.
    pub base_ref: String,
    /// The ref git is given.
    pub comparison_ref: String,
}

/// Finds the base a branch was cut from; the status of a checkout owns that rule.
pub trait BaseBranches: Send + Sync {
    /// The base of `branch`, which may be the branch's own remote counterpart.
    fn comparison_base(
        &self,
        cwd: &Path,
        branch: &str,
        cancel: &CancellationToken,
    ) -> impl Future<Output = Result<Option<ComparisonBase>, DriverError>> + Send;
}

/// What the branch-range side of a preview compares.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Comparison {
    pub base_ref: Option<String>,
    /// A commit id or `HEAD`; `None` for a working-tree-only read.
    pub merge_base: Option<String>,
}

pub(super) struct Commit {
    pub sha: String,
    pub parent: String,
}

pub(super) fn commit_error(cwd: &Path, detail: &str) -> DriverError {
    GitCommandError {
        command: "git cat-file".to_owned(),
        ..GitCommandError::new("GitVcsDriver.reviewCommit", cwd, detail)
    }
    .into()
}

fn is_object_id(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.bytes().all(|b| b.is_ascii_hexdigit())
}

impl<B: BaseBranches> Reviewer<B> {
    /// An explicitly named base as a full ref, so a similarly named branch or tag cannot shadow
    /// it.
    async fn explicit_base(
        &self,
        cwd: &Path,
        base_ref: &str,
        cancel: &CancellationToken,
    ) -> Result<ComparisonBase, DriverError> {
        let found = |comparison_ref: String| ComparisonBase {
            base_ref: base_ref.to_owned(),
            comparison_ref,
        };
        let full = if base_ref.starts_with("refs/heads/") || base_ref.starts_with("refs/remotes/") {
            Some(base_ref.to_owned())
        } else if base_ref.contains('/') && !base_ref.starts_with("refs/") {
            Some(format!("refs/remotes/{base_ref}"))
        } else {
            None
        };
        if let Some(full) = full {
            let call = Call::new(
                "GitVcsDriver.resolveComparisonBaseRef",
                cwd,
                ["show-ref", "--verify", "--quiet", &full],
            )
            .allow_failure();
            if self.driver.run(call, cancel).await?.exit_code == 0 {
                return Ok(found(full));
            }
        }
        if !base_ref.starts_with("refs/") {
            let local = format!("refs/heads/{base_ref}");
            let call = Call::new(
                "GitVcsDriver.branchExists",
                cwd,
                ["show-ref", "--verify", "--quiet", &local],
            )
            .timeout(Some(std::time::Duration::from_secs(5)))
            .allow_failure();
            if self.driver.run(call, cancel).await?.exit_code == 0 {
                return Ok(found(local));
            }
        }
        Ok(found(base_ref.to_owned()))
    }

    pub(super) async fn merge_base(
        &self,
        cwd: &Path,
        branch: Option<&str>,
        explicit: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<Comparison, DriverError> {
        let base = match (explicit, branch) {
            (Some(explicit), _) => Some(self.explicit_base(cwd, explicit, cancel).await?),
            (None, Some(branch)) => match self.bases.comparison_base(cwd, branch, cancel).await {
                Ok(base) => base,
                Err(DriverError::Cancelled) => return Err(DriverError::Cancelled),
                Err(_) => None,
            },
            (None, None) => None,
        };
        let head_only = Comparison {
            base_ref: None,
            merge_base: Some("HEAD".to_owned()),
        };
        let Some(base) = base else {
            return Ok(head_only);
        };
        let call = Call::new(
            "GitVcsDriver.resolveReviewMergeBase",
            cwd,
            [
                "merge-base",
                "--end-of-options",
                &base.comparison_ref,
                "HEAD",
            ],
        )
        .allow_failure();
        let output = self.driver.run(call.clone(), cancel).await?;
        let merge_base = js_trim(&output.stdout);
        if output.exit_code != 0 || merge_base.is_empty() {
            let head = Call::new(
                "GitVcsDriver.resolveReviewMergeBase.head",
                cwd,
                ["rev-parse", "--verify", "--quiet", "HEAD"],
            )
            .allow_failure();
            if explicit.is_none() && self.driver.run(head, cancel).await?.exit_code != 0 {
                return Ok(head_only);
            }
            return Err(GitCommandError {
                exit_code: Some(output.exit_code),
                ..call.error(format!(
                    "Could not find a common commit between '{}' and HEAD.",
                    base.base_ref
                ))
            }
            .into());
        }
        Ok(Comparison {
            merge_base: Some(merge_base.to_owned()),
            base_ref: Some(base.base_ref),
        })
    }

    pub(super) async fn review_commit(
        &self,
        cwd: &Path,
        sha: &str,
        cancel: &CancellationToken,
    ) -> Result<Commit, DriverError> {
        let gone = "Selected commit is invalid or no longer available.";
        if !is_object_id(sha) {
            return Err(commit_error(cwd, gone));
        }
        let object = Call::new(
            "GitVcsDriver.reviewCommit.parents",
            cwd,
            ["cat-file", "commit", sha],
        )
        .var("GIT_NO_LAZY_FETCH", "1")
        .allow_failure();
        let object = self.driver.run(object, cancel).await?;
        if object.exit_code != 0 {
            return Err(commit_error(cwd, gone));
        }
        // The raw object keeps the parents a shallow clone grafts away, so a boundary is not a
        // root.
        let parent = object
            .stdout
            .split('\n')
            .nth(1)
            .and_then(|line| line.strip_prefix("parent "));
        let parent = match parent {
            Some(parent) => {
                let present = Call::new(
                    "GitVcsDriver.reviewCommit.parent",
                    cwd,
                    ["cat-file", "-e", &format!("{parent}^{{commit}}")],
                )
                .var("GIT_NO_LAZY_FETCH", "1")
                .allow_failure();
                if self.driver.run(present, cancel).await?.exit_code != 0 {
                    return Err(commit_error(
                        cwd,
                        "Selected commit's parent is not available locally.",
                    ));
                }
                parent.to_owned()
            }
            None => self.driver.empty_tree(cwd, cancel).await?,
        };
        Ok(Commit {
            sha: sha.to_ascii_lowercase(),
            parent,
        })
    }

    pub(super) async fn commit_subject(
        &self,
        cwd: &Path,
        sha: &str,
        cancel: &CancellationToken,
    ) -> Result<String, DriverError> {
        let call = Call::new(
            "GitVcsDriver.readReviewCommitMessage",
            cwd,
            [
                "show",
                "-s",
                "--no-notes",
                "--no-show-signature",
                "--encoding=UTF-8",
                "--format=%s",
                sha,
            ],
        )
        .truncate_at(8_192);
        let stdout = self.driver.stdout(call, cancel).await?;
        let line = stdout.split('\n').next().unwrap_or("");
        Ok(grapheme_prefix(line, SUBJECT_LIMIT).to_owned())
    }

    /// The commits of the checked-out branch since it left its base.
    ///
    /// # Errors
    /// If git fails or its answer cannot be read.
    pub async fn branch_commits(
        &self,
        input: &BranchCommitsInput,
        cancel: &CancellationToken,
    ) -> Result<BranchCommitsResult, DriverError> {
        let nothing = BranchCommitsResult {
            commits: Vec::new(),
            truncated: false,
        };
        let Some(Resolved {
            root,
            current_branch,
        }) = self.repository(Path::new(&input.cwd), true, cancel).await?
        else {
            return Ok(nothing);
        };
        let head = Call::new(
            "GitVcsDriver.getReviewBranchCommits.head",
            &root,
            ["rev-parse", "--verify", "--quiet", "HEAD"],
        )
        .allow_failure();
        let head = self.driver.run(head, cancel).await?;
        if head.exit_code != 0 {
            if head.exit_code == 1 && js_trim(&head.stderr).is_empty() {
                return Ok(nothing);
            }
            return Err(commit_error(
                &root,
                "Could not resolve the current branch commit.",
            ));
        }
        let comparison = self
            .merge_base(
                &root,
                current_branch.as_deref(),
                input.base_ref.as_deref(),
                cancel,
            )
            .await?;
        let range = format!(
            "{}..HEAD",
            comparison.merge_base.as_deref().unwrap_or("HEAD")
        );
        let call = Call::new(
            "GitVcsDriver.getReviewBranchCommits",
            &root,
            [
                "log",
                "-z",
                "--no-notes",
                "--no-show-signature",
                "--encoding=UTF-8",
                "--format=%H%x00%s%x00%cI",
                &format!("--max-count={}", BRANCH_COMMIT_LIMIT + 1),
                &range,
            ],
        )
        .truncate_at(COMMIT_METADATA_MAX_OUTPUT_BYTES);
        let output = self.driver.run(call, cancel).await?;
        let unreadable = || commit_error(&root, "Could not read branch commit metadata.");
        if !output.stdout_truncated && !output.stdout.is_empty() && !output.stdout.ends_with('\0') {
            return Err(unreadable());
        }
        let mut fields: Vec<&str> = output.stdout.split('\0').collect();
        // What follows the last NUL is empty or cut.
        fields.pop();
        static OBJECT_ID: LazyLock<Option<Regex>> =
            LazyLock::new(|| pattern(r"(?i)^(?:[0-9a-f]{40}|[0-9a-f]{64})$"));
        let mut commits = Vec::new();
        for [sha, subject, committed_at] in fields
            .as_chunks::<3>()
            .0
            .iter()
            .take(BRANCH_COMMIT_LIMIT + 1)
        {
            let valid = OBJECT_ID.as_ref().is_some_and(|regex| regex.is_match(sha));
            if !valid || committed_at.is_empty() {
                return Err(unreadable());
            }
            commits.push(BranchCommit {
                sha: (*sha).to_owned(),
                subject: grapheme_prefix(subject, SUBJECT_LIMIT).to_owned(),
                committed_at: (*committed_at).to_owned(),
            });
        }
        if output.stdout_truncated && commits.is_empty() {
            return Err(commit_error(
                &root,
                "Branch commit metadata exceeds the response limit.",
            ));
        }
        let truncated = output.stdout_truncated || commits.len() > BRANCH_COMMIT_LIMIT;
        commits.truncate(BRANCH_COMMIT_LIMIT);
        Ok(BranchCommitsResult { commits, truncated })
    }
}
