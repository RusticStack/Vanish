//! A scratch index in which untracked files are intent-to-add, so `git diff` shows them.

use std::collections::HashSet;
use std::path::Path;

use tokio_util::sync::CancellationToken;

use crate::commit::{copy_index, nul_paths};
use crate::exec::{Call, CommitDriver, DriverError};
use crate::git::EnvChanges;
use crate::paths;

pub(super) const METADATA_MAX_OUTPUT_BYTES: usize = 16 * 1024 * 1024;
const MAX_FILES: usize = 5_000;
const MAX_BYTES: u64 = 256 * 1024 * 1024;

const SCRATCH_CONFIG: [&str; 4] = [
    "-c",
    "core.splitIndex=false",
    "-c",
    "splitIndex.sharedIndexExpire=never",
];

/// The index to diff with, if any.
#[derive(Default)]
pub(super) struct UntrackedIndex {
    pub env: Option<EnvChanges>,
    /// Some files did not fit the size budget.
    pub omitted: bool,
    _directory: Option<tempfile::TempDir>,
}

impl CommitDriver {
    pub(super) async fn list_untracked(
        &self,
        cwd: &Path,
        path_args: &[String],
        isolated: bool,
        cancel: &CancellationToken,
    ) -> Result<Vec<String>, DriverError> {
        let list = |with_tree: bool| {
            let mut args = vec!["ls-files", "--others", "--exclude-standard"];
            if with_tree {
                args.push("--with-tree=HEAD");
            }
            args.extend(["-z", "--"]);
            let call = Call::new("GitVcsDriver.review.listUntracked", cwd, args)
                .args_from(path_args)
                .max_output(METADATA_MAX_OUTPUT_BYTES);
            if with_tree {
                call.allow_failure()
            } else {
                call
            }
        };
        // An isolated index skips the staged-deletion read, so `--with-tree` drops those here. It
        // fails only without a HEAD, where nothing can be a staged deletion.
        let mut output = self.run(list(isolated), cancel).await?;
        if output.exit_code != 0 {
            output = self.run(list(false), cancel).await?;
        }
        Ok(nul_paths(&output.stdout, output.stdout_truncated)
            .into_iter()
            .map(str::to_owned)
            .collect())
    }

    /// `None` when the untracked files cannot be shown completely or in part.
    ///
    /// `listed` is what `path_args` name, when all of it is already known to be untracked.
    pub(super) async fn untracked_index(
        &self,
        cwd: &Path,
        path_args: &[String],
        only_path: Option<&str>,
        listed: Option<&[String]>,
        cancel: &CancellationToken,
    ) -> Result<Option<UntrackedIndex>, DriverError> {
        // Only the untracked path itself in the pathspec: a rename's tracked previous path needs
        // its real index entry.
        let isolated = listed.is_some() || (only_path.is_some() && path_args.len() == 1);
        let untracked = match listed {
            Some(listed) => listed.to_vec(),
            None => match self.list_untracked(cwd, path_args, isolated, cancel).await {
                Ok(untracked) => untracked,
                Err(DriverError::Cancelled) => return Err(DriverError::Cancelled),
                Err(_) => return Ok(None),
            },
        };
        // `ls-files` lists a nested repository with a trailing slash; its diff path has none.
        let found: Vec<String> = untracked
            .into_iter()
            .filter(|path| {
                only_path.is_none_or(|only| path.strip_suffix('/').unwrap_or(path) == only)
            })
            .collect();
        if found.is_empty() {
            return Ok(Some(UntrackedIndex::default()));
        }
        if found.len() > MAX_FILES {
            return Ok(None);
        }
        self.review_index(cwd, found, isolated, cancel).await
    }

    async fn review_index(
        &self,
        cwd: &Path,
        untracked: Vec<String>,
        isolated: bool,
        cancel: &CancellationToken,
    ) -> Result<Option<UntrackedIndex>, DriverError> {
        let failed = |_: std::io::Error| -> DriverError {
            Call::new("GitVcsDriver.prepareReviewIndex", cwd, ["diff"])
                .error("Could not prepare the review index.")
                .into()
        };
        // Staged deletions never enter the index, so their worktree copies must not spend budget.
        let (deleted, index_path) = if isolated {
            (String::new(), None)
        } else {
            let deleted = Call::new(
                "GitVcsDriver.readUnifiedWorkingTreeReviewDiff.stagedDeletions",
                cwd,
                [
                    "diff",
                    "--cached",
                    "--no-renames",
                    "--name-only",
                    "--diff-filter=D",
                    "-z",
                    "HEAD",
                    "--",
                ],
            )
            .allow_failure()
            .max_output(METADATA_MAX_OUTPUT_BYTES);
            let index = self.git_paths(
                "GitVcsDriver.readUnifiedWorkingTreeReviewDiff.indexPath",
                cwd,
                &["index"],
                cancel,
            );
            let (deleted, index) = tokio::try_join!(self.stdout(deleted, cancel), index)?;
            (deleted, Some(paths::resolve(cwd, index.concat())))
        };
        let deleted: HashSet<&str> = deleted.split('\0').collect();

        let mut sizes: Vec<(String, u64)> = Vec::new();
        for path in untracked {
            if deleted.contains(path.as_str()) {
                continue;
            }
            // A nested repository with no commits cannot be indexed: git before 2.53 fails the
            // add, and later versions accept it and then fail every diff.
            if path.ends_with('/') {
                let call = Call::new(
                    "GitVcsDriver.readUnifiedWorkingTreeReviewDiff.nestedRepositoryHead",
                    &paths::resolve(cwd, &path),
                    ["rev-parse", "--verify", "--quiet", "HEAD"],
                )
                .allow_failure();
                if self.run(call, cancel).await?.exit_code == 1 {
                    continue;
                }
            }
            match tokio::fs::symlink_metadata(paths::resolve(cwd, &path)).await {
                Ok(info) => sizes.push((path, if info.is_file() { info.len() } else { 0 })),
                // A path deleted since it was listed would fail the whole intent-to-add.
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => sizes.push((path, 0)),
            }
        }
        // Smallest first, so which files fit does not depend on how their names sort.
        sizes.sort_by_key(|(_, size)| *size);
        let total = sizes.len();
        let mut bytes = 0_u64;
        let mut add = Vec::new();
        for (path, size) in sizes {
            bytes = bytes.saturating_add(size);
            if bytes > MAX_BYTES {
                break;
            }
            add.extend_from_slice(path.as_bytes());
            add.push(0);
        }
        let omitted = add.iter().filter(|&&byte| byte == 0).count() < total;
        if add.is_empty() {
            return Ok(Some(UntrackedIndex {
                omitted,
                ..UntrackedIndex::default()
            }));
        }

        let directory = tempfile::Builder::new()
            .prefix(&format!("t3code-review-index-{}-", std::process::id()))
            .tempdir()
            .map_err(failed)?;
        // Holding only the added paths, an isolated index diffs the same under the pathspec as a
        // copy of the real one. Git reads the missing file as an empty index.
        let scratch = directory.path().join("index");
        let env: EnvChanges = vec![("GIT_INDEX_FILE".into(), Some(scratch.clone().into()))];
        if let Some(index) = index_path {
            if tokio::fs::try_exists(&index).await.map_err(failed)? {
                copy_index(&index, &scratch).await.map_err(failed)?;
            } else {
                let call = Call::new(
                    "GitVcsDriver.review.emptyIndex",
                    cwd,
                    ["read-tree", "--empty"],
                )
                .env(&env);
                self.run(call, cancel).await?;
            }
            let call = Call::new(
                "GitVcsDriver.readUnifiedWorkingTreeReviewDiff.expandSplitIndex",
                cwd,
                SCRATCH_CONFIG
                    .into_iter()
                    .chain(["update-index", "--no-split-index"]),
            )
            .env(&env);
            self.run(call, cancel).await?;
        }
        let sparse = self.git_at_least(cwd, 34, cancel).await?;
        let mut args: Vec<&str> = SCRATCH_CONFIG.to_vec();
        // Avoid redundant tracked-entry pathspec matching in this disposable index.
        args.extend(["-c", "core.preloadIndex=false"]);
        // Sparse checkout refuses to add untracked files outside the cone (git 2.34+), and turning
        // it off instead corrupts a sparse index's directory entries.
        if !sparse {
            args.extend(["-c", "core.sparseCheckout=false"]);
        }
        args.extend(["--literal-pathspecs", "add"]);
        if sparse {
            args.push("--sparse");
        }
        args.extend([
            "--intent-to-add",
            "--pathspec-from-file=-",
            "--pathspec-file-nul",
        ]);
        let call = Call::new(
            "GitVcsDriver.readUnifiedWorkingTreeReviewDiff.addUntracked",
            cwd,
            args,
        )
        .env(&env)
        .stdin(add)
        .allow_failure();
        // One listed path that vanished or became ignored since `ls-files` fails the whole add.
        if self.run(call, cancel).await?.exit_code != 0 {
            return Ok(None);
        }
        Ok(Some(UntrackedIndex {
            env: Some(env),
            omitted,
            _directory: Some(directory),
        }))
    }
}
