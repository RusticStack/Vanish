//! Restore: make the working tree and index match a checkpoint.

mod lfs;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tokio_util::sync::CancellationToken;

use super::{Checkpoints, LONG_PATHS, enabled, excluded_pathspecs, owned};
use crate::error::{OutputStream, VcsError};
use crate::git::GitCommand;

const OPERATION: &str = "GitVcsDriver.checkpoints.restoreCheckpoint";
const CLEAN_PASSES: usize = 4;

/// What to restore.
#[derive(Debug, Clone, Default)]
pub struct RestoreInput {
    pub cwd: PathBuf,
    pub checkpoint_ref: String,
    /// Restore HEAD when the checkpoint is gone.
    pub fallback_to_head: bool,
    /// Folders below `cwd` the restore leaves as they are, as in a capture.
    pub exclude_paths: Vec<String>,
}

fn removed_something(stdout: &str) -> bool {
    stdout.lines().any(|line| line.starts_with("Removing "))
}

impl Checkpoints {
    /// Makes the working tree and index match the checkpoint. False, changing nothing, when there
    /// is no such checkpoint.
    ///
    /// # Errors
    /// If git cannot restore or cannot remove every file the checkpoint lacks.
    pub async fn restore(&self, input: RestoreInput) -> Result<bool, VcsError> {
        let this = self.clone();
        owned(move |cancel| async move { this.restore_task(&input, &cancel).await }).await
    }

    fn restore_task<'a>(
        &'a self,
        input: &'a RestoreInput,
        cancel: &'a CancellationToken,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<bool, VcsError>> + Send + 'a>> {
        Box::pin(async move {
            let cwd = input.cwd.as_path();
            let mut commit = self
                .resolve_checkpoint(cwd, &input.checkpoint_ref, cancel)
                .await?;
            if commit.is_none() && input.fallback_to_head {
                commit = self.resolve_head(cwd, cancel).await?;
            }
            let Some(commit) = commit else {
                return Ok(false);
            };
            // Folders with checkpoints of their own are another restore's to change.
            let mut scope = vec![".".to_owned()];
            scope.extend(excluded_pathspecs(&input.exclude_paths));

            // Queued commands preserve user staging; a cancelled restore that already started
            // changing files leaves a reset index behind.
            let mutating = Arc::new(AtomicBool::new(false));
            let result = self
                .restore_files(cwd, &commit, &scope, &mutating, cancel)
                .await;
            if cancel.is_cancelled() {
                if mutating.load(Ordering::Acquire) {
                    let _ = self
                        .reset_index(cwd, &scope, &CancellationToken::new())
                        .await;
                }
                return Err(VcsError::Cancelled);
            }
            result?;
            if !self.has_gitlinks(cwd, cancel).await? {
                return Ok(true);
            }
            self.restore_submodules(input, cancel).await?;
            Ok(true)
        })
    }

    /// A submodule without this ref was not captured, and restoring it to HEAD would lose edits.
    /// The root is already restored, so a failing submodule must not hide that from the caller.
    async fn restore_submodules(
        &self,
        input: &RestoreInput,
        cancel: &CancellationToken,
    ) -> Result<(), VcsError> {
        let submodules = match self.list_submodules(&input.cwd, cancel).await {
            Ok(submodules) => submodules,
            Err(VcsError::Cancelled) => return Err(VcsError::Cancelled),
            Err(error) => {
                tracing::warn!(cwd = %input.cwd.display(), %error, "submodule checkpoint restore failed");
                return Ok(());
            }
        };
        for cwd in submodules {
            let child = RestoreInput {
                cwd: cwd.clone(),
                checkpoint_ref: input.checkpoint_ref.clone(),
                ..RestoreInput::default()
            };
            match self.restore_task(&child, cancel).await {
                Ok(_) => {}
                Err(VcsError::Cancelled) => return Err(VcsError::Cancelled),
                Err(error) => {
                    tracing::warn!(cwd = %cwd.display(), %error, "submodule checkpoint restore failed");
                }
            }
        }
        Ok(())
    }

    async fn recreate_workspace(&self, cwd: &Path) -> Result<(), VcsError> {
        tokio::fs::create_dir_all(cwd).await.map_err(|error| {
            VcsError::exit(
                OPERATION,
                "git restore",
                cwd,
                0,
                format!("Could not recreate the checkpoint workspace: {error}"),
            )
        })
    }

    async fn reset_index(
        &self,
        cwd: &Path,
        scope: &[String],
        cancel: &CancellationToken,
    ) -> Result<(), VcsError> {
        // On Windows clean can remove './' and exit 0.
        self.recreate_workspace(cwd).await?;
        let command = GitCommand::new(OPERATION, cwd)
            .args(LONG_PATHS)
            .args(["reset", "--quiet", "--"])
            .args(scope);
        self.run(command, cancel).await?;
        Ok(())
    }

    async fn restore_files(
        &self,
        cwd: &Path,
        commit: &str,
        scope: &[String],
        mutating: &Arc<AtomicBool>,
        cancel: &CancellationToken,
    ) -> Result<(), VcsError> {
        let tracked = GitCommand::new(OPERATION, cwd)
            .args(["ls-files", "--cached"])
            .arg(format!("--with-tree={commit}"))
            .args(["-z", "--"])
            .args(scope)
            .max_output(1);
        let mut attributes = lfs::Attributes::default();
        let tracked = self
            .git()
            .run_streaming(
                tracked,
                &mut |stream, chunk| {
                    if stream == OutputStream::Stdout {
                        attributes.observe(chunk);
                    }
                },
                cancel,
            )
            .await?;
        // An empty index and checkpoint have nothing for git restore's pathspec to match.
        if !tracked.stdout.is_empty() {
            let config = GitCommand::new(OPERATION, cwd)
                .args([
                    "config",
                    "--null",
                    "--get-regexp",
                    r"^(core\.(sparsecheckout|ignorecase|attributesfile)|filter\.lfs\.(process|smudge)|lfs\.storage|url\..+\.insteadof)$",
                ])
                .env_remove("GIT_CONFIG")
                .env_remove("GIT_CONFIG_PARAMETERS")
                .fail_on_output_limit()
                .allow_failure();
            let config = self.run(config, cancel).await?;
            if !matches!(config.exit_code, 0 | 1) || config.stdout_invalid_utf8 {
                return Err(VcsError::exit(
                    OPERATION,
                    "git config",
                    cwd,
                    config.exit_code,
                    "Could not verify the checkout settings before restoring the checkpoint.",
                ));
            }
            let sparse = enabled(&config.stdout, "core.sparsecheckout");
            let ignore_case = enabled(&config.stdout, "core.ignorecase");

            let mut restore = GitCommand::new(OPERATION, cwd).args(LONG_PATHS);
            if attributes.may_use_lfs(cwd, &config.stdout).await
                && lfs::check(self, cwd, commit, scope, &config.stdout, cancel).await?
            {
                restore = restore.with_checkpoint_lfs().env("GIT_ATTR_SOURCE", commit);
            }
            let restore = restore.args(["restore", "--source", commit, "--worktree", "--staged"]);
            // restore leaves skip-worktree paths alone. Outside a sparse checkout every such bit
            // was set by hand and capture recorded the file, so override them all.
            let mut restore_all = restore.clone();
            if !sparse {
                restore_all = restore_all.arg("--ignore-skip-worktree-bits");
            }
            let restore_all = restore_all.arg("--").args(scope).flag_spawn(mutating);
            self.run(restore_all.clone(), cancel).await?;
            self.recreate_workspace(cwd).await?;
            // restore writes and removes in one pass in index order, so on a case-insensitive
            // volume removing `components/a` deletes the `Components/a` it just wrote. The index
            // now matches the checkpoint, so a second pass only writes back what is missing.
            if ignore_case {
                let missing = GitCommand::new(OPERATION, cwd)
                    .args(LONG_PATHS)
                    .args(["ls-files", "--deleted", "-z", "--"])
                    .args(scope)
                    .max_output(1);
                if !self.run(missing, cancel).await?.stdout.is_empty() {
                    self.run(restore_all, cancel).await?;
                }
            }
            if sparse {
                // Sparse exclusions stay excluded; only skip-worktree paths the rules select are
                // manual. A Git without these options keeps the plain restore's result.
                let manual = match self.manual_skip_worktree(cwd, scope, cancel).await {
                    Ok(manual) => manual,
                    Err(VcsError::Cancelled) => return Err(VcsError::Cancelled),
                    Err(_) => Vec::new(),
                };
                if !manual.is_empty() {
                    let stdin: String = manual
                        .iter()
                        .map(|entry| format!(":(top,literal){entry}\0"))
                        .collect();
                    let command = restore
                        .args([
                            "--ignore-skip-worktree-bits",
                            "--pathspec-from-file=-",
                            "--pathspec-file-nul",
                        ])
                        .stdin(stdin);
                    self.run(command, cancel).await?;
                }
            }
        }
        self.clean(cwd, scope, mutating, cancel).await?;
        self.reset_index(cwd, scope, cancel).await
    }

    /// The index can be huge; keep only the `S`/`s` records of its listing.
    async fn manual_skip_worktree(
        &self,
        cwd: &Path,
        scope: &[String],
        cancel: &CancellationToken,
    ) -> Result<Vec<String>, VcsError> {
        let listing = GitCommand::new(OPERATION, cwd)
            .args(["ls-files", "--full-name", "--sparse", "-v", "-z", "--"])
            .args(scope)
            .max_output(4096);
        let mut skipped: Vec<String> = Vec::new();
        let mut record_start = true;
        let mut keep = false;
        let mut record: Vec<u8> = Vec::new();
        let mut sink = |stream, chunk: &[u8]| {
            if stream != OutputStream::Stdout {
                return;
            }
            let mut start = 0;
            while start < chunk.len() {
                let end = chunk[start..]
                    .iter()
                    .position(|&b| b == 0)
                    .map(|at| start + at);
                if record_start {
                    keep = chunk[start] == b'S' || chunk[start] == b's';
                    record.clear();
                }
                if keep {
                    record.extend_from_slice(&chunk[start..end.unwrap_or(chunk.len())]);
                    if end.is_some() {
                        let entry = record.get(2..).unwrap_or_default();
                        // Sparse directory entries are exclusions; stdin cannot carry non-UTF-8.
                        if entry.last() != Some(&b'/')
                            && let Ok(entry) = std::str::from_utf8(entry)
                        {
                            skipped.push(entry.to_owned());
                        }
                        record.clear();
                    }
                }
                record_start = end.is_some();
                let Some(end) = end else { break };
                start = end + 1;
            }
        };
        self.git().run_streaming(listing, &mut sink, cancel).await?;
        if skipped.is_empty() {
            return Ok(skipped);
        }
        let stdin: String = skipped.iter().map(|path| format!("{path}\0")).collect();
        // check-rules echoes a subset of its input, so the input size bounds its output.
        let rules = GitCommand::new(OPERATION, cwd)
            .args(["sparse-checkout", "check-rules", "-z"])
            .max_output(stdin.len())
            .fail_on_output_limit()
            .stdin(stdin);
        let rules = self.run(rules, cancel).await?;
        Ok(rules
            .stdout
            .split('\0')
            .filter(|entry| !entry.is_empty())
            .map(str::to_owned)
            .collect())
    }

    async fn clean(
        &self,
        cwd: &Path,
        scope: &[String],
        mutating: &Arc<AtomicBool>,
        cancel: &CancellationToken,
    ) -> Result<(), VcsError> {
        let clean = GitCommand::new(OPERATION, cwd)
            .args(LONG_PATHS)
            .args(["clean", "-fd", "--"])
            .args(scope)
            .env("LC_ALL", "C")
            .allow_failure()
            .flag_spawn(mutating);
        let mut cleaned = self.run(clean.clone(), cancel).await?;
        // Removing a new .gitignore exposes the files it hid; clean again until nothing is left.
        let mut pass = 1;
        while pass < CLEAN_PASSES && cleaned.exit_code == 0 && removed_something(&cleaned.stdout) {
            self.recreate_workspace(cwd).await?;
            cleaned = self.run(clean.clone(), cancel).await?;
            pass += 1;
        }
        if cleaned.exit_code == 0 && removed_something(&cleaned.stdout) {
            self.recreate_workspace(cwd).await?;
            let preview = GitCommand::new(OPERATION, cwd)
                .args(LONG_PATHS)
                .args(["clean", "-dn", "--"])
                .args(scope)
                .env("LC_ALL", "C");
            let remaining = self.run(preview, cancel).await?;
            if remaining
                .stdout
                .lines()
                .any(|line| line.starts_with("Would remove "))
            {
                self.reset_index(cwd, scope, cancel).await?;
                return Err(VcsError::exit(
                    OPERATION,
                    "git clean",
                    cwd,
                    0,
                    "Could not clean the checkpoint workspace: untracked files remain.",
                ));
            }
        }
        if cleaned.exit_code != 0 {
            // Git can remove every child, then fail trying to remove './' itself.
            let stderr = cleaned.stderr.trim();
            let emptied = cleaned.exit_code == 1
                && stderr
                    .strip_prefix("warning: failed to remove ./: ")
                    .is_some_and(|reason| !reason.is_empty() && !reason.contains('\n'))
                && is_empty_directory(cwd).await;
            if !emptied {
                self.reset_index(cwd, scope, cancel).await?;
                return Err(VcsError::exit(
                    OPERATION,
                    "git clean",
                    cwd,
                    cleaned.exit_code,
                    if stderr.is_empty() {
                        "Could not clean the checkpoint workspace."
                    } else {
                        stderr
                    },
                ));
            }
        }
        Ok(())
    }
}

async fn is_empty_directory(path: &Path) -> bool {
    match tokio::fs::read_dir(path).await {
        Ok(mut entries) => matches!(entries.next_entry().await, Ok(None)),
        Err(_) => false,
    }
}
