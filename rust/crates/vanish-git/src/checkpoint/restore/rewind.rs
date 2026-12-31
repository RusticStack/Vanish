//! A conversation rewind can span several repositories and populated submodules.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tokio_util::sync::CancellationToken;

use super::{Checkpoints, GitCommand, OPERATION, RestoreInput, VcsError, owned};
use crate::checkpoint::{CHECKPOINT_REFS_PREFIX, CaptureInput};
use crate::commit::{IndexLock, copy_index, lock_path};
use crate::git::chomp;

/// A checked root and the populated submodules that have this checkpoint.
pub struct RestorePlan {
    input: RestoreInput,
    targets: Vec<Target>,
}

struct Target {
    cwd: PathBuf,
    commit: String,
    scope: Vec<String>,
    index: PathBuf,
}

struct Backup {
    target: Target,
    before: String,
    index_copy: Option<PathBuf>,
    mutating: Arc<AtomicBool>,
}

fn unavailable(cwd: &Path, detail: impl Into<String>) -> VcsError {
    VcsError::exit(OPERATION, "git restore", cwd, 1, detail)
}

impl Checkpoints {
    /// Restore one checkpoint, leaving the index reset to HEAD. A missing ref returns
    /// false without changing anything.
    ///
    /// # Errors
    /// If Git cannot inspect or restore any part of the checkout.
    pub async fn restore(&self, input: RestoreInput) -> Result<bool, VcsError> {
        let Some(plan) = self.prepare_restore(input).await? else {
            return Ok(false);
        };
        let this = self.clone();
        owned(move |cancel| async move {
            for target in plan.targets {
                let mutating = Arc::default();
                let result = this
                    .restore_files(
                        &target.cwd,
                        &target.commit,
                        &target.scope,
                        &mutating,
                        &cancel,
                    )
                    .await;
                if cancel.is_cancelled() {
                    // A queued command must not reset user staging on cancellation.
                    if mutating.load(Ordering::Acquire) {
                        let _ = this
                            .reset_index(&target.cwd, &target.scope, &CancellationToken::new())
                            .await;
                    }
                    return Err(VcsError::Cancelled);
                }
                result?;
            }
            Ok(true)
        })
        .await
    }

    /// Pin the commits and check local LFS availability before changing provider history.
    /// A missing root ref returns `None`. Uncaptured submodules are left alone.
    ///
    /// # Errors
    /// If any checkout cannot be inspected or needs unavailable objects.
    pub async fn prepare_restore(
        &self,
        input: RestoreInput,
    ) -> Result<Option<RestorePlan>, VcsError> {
        let cancel = CancellationToken::new();
        let _guard = cancel.clone().drop_guard();
        let mut pending = vec![(input.cwd.clone(), input.scope())];
        let mut targets = Vec::new();
        while let Some((cwd, scope)) = pending.pop() {
            let mut commit = self
                .resolve_checkpoint(&cwd, &input.checkpoint_ref, &cancel)
                .await?;
            if commit.is_none() && targets.is_empty() && input.fallback_to_head {
                commit = self.resolve_head(&cwd, &cancel).await?;
            }
            let Some(commit) = commit else {
                if targets.is_empty() {
                    return Ok(None);
                }
                continue;
            };
            self.settings(&cwd, &commit, &scope, &cancel).await?;
            let path = GitCommand::new(OPERATION, &cwd)
                .args(["rev-parse", "--path-format=absolute", "--git-path", "index"])
                .fail_on_output_limit();
            let path = self.run(path, &cancel).await?;
            let index = PathBuf::from(chomp(&path.stdout));
            if path.stdout_invalid_utf8 || !index.is_absolute() {
                return Err(unavailable(&cwd, "Could not locate Git's index."));
            }
            if tokio::fs::try_exists(lock_path(&index))
                .await
                .unwrap_or(true)
            {
                return Err(unavailable(&cwd, "Git's index.lock is held or unreadable."));
            }
            if self.has_gitlinks(&cwd, &cancel).await? {
                let children = self.list_submodules(&cwd, &cancel).await?;
                pending.extend(
                    children
                        .into_iter()
                        .rev()
                        .map(|path| (path, vec![".".to_owned()])),
                );
            }
            targets.push(Target {
                cwd,
                commit,
                scope,
                index,
            });
        }
        Ok(Some(RestorePlan { input, targets }))
    }

    /// Apply checked targets together, compensating only checkouts a command started changing.
    ///
    /// # Errors
    /// If a snapshot, local object check, or restore fails.
    pub async fn restore_prepared(&self, plans: Vec<RestorePlan>) -> Result<(), VcsError> {
        let this = self.clone();
        owned(move |cancel| async move {
            let mut saved = Vec::new();
            let mut refs = Vec::new();
            let result = this
                .apply_plans(plans, &mut saved, &mut refs, &cancel)
                .await;
            let cleanup = CancellationToken::new();
            let mut recovered = true;
            if result.is_err() {
                for backup in saved.iter().rev() {
                    if !backup.mutating.load(Ordering::Acquire) {
                        continue;
                    }
                    let target = &backup.target;
                    let files = this
                        .restore_files(
                            &target.cwd,
                            &backup.before,
                            &target.scope,
                            &backup.mutating,
                            &cleanup,
                        )
                        .await;
                    let index = backup.restore_index().await;
                    if files.is_err() || index.is_err() {
                        tracing::warn!(
                            cwd = %target.cwd.display(), ?files, ?index,
                            "Failed to put a checkout back after a rewind"
                        );
                        recovered = false;
                    }
                }
            }
            if recovered {
                for backup in saved {
                    if let Some(copy) = backup.index_copy {
                        let _ = tokio::fs::remove_file(copy).await;
                    }
                }
                for (cwd, reference) in refs {
                    if let Err(error) = this.delete_task(&cwd, &[reference], &cleanup).await {
                        tracing::debug!(%error, "Kept a pre-rewind snapshot");
                    }
                }
            } else {
                tracing::warn!(?refs, "Kept pre-rewind snapshots for recovery");
            }
            result
        })
        .await
    }

    async fn apply_plans(
        &self,
        plans: Vec<RestorePlan>,
        saved: &mut Vec<Backup>,
        refs: &mut Vec<(PathBuf, String)>,
        cancel: &CancellationToken,
    ) -> Result<(), VcsError> {
        for plan in plans {
            // A previous failed compensation may still need its ref and index copy.
            let id = uuid::Uuid::new_v4();
            let reference = format!("{CHECKPOINT_REFS_PREFIX}/pre-rewind/{id}");
            refs.push((plan.input.cwd.clone(), reference.clone()));
            let capture = CaptureInput {
                cwd: plan.input.cwd,
                checkpoint_ref: reference.clone(),
                previous_checkpoint_ref: None,
                exclude_paths: plan.input.exclude_paths,
            };
            self.capture_task(capture, &mut None, cancel).await?;
            for target in plan.targets {
                // Capture tolerates a failed submodule by dropping its ref. We need
                // an undo for every populated submodule we are about to modify.
                let before = self
                    .resolve_checkpoint(&target.cwd, &reference, cancel)
                    .await?
                    .ok_or_else(|| unavailable(&target.cwd, "Missing pre-rewind snapshot."))?;
                let index_copy = target.save_index(id).await?;
                saved.push(Backup {
                    target,
                    before,
                    index_copy,
                    mutating: Arc::default(),
                });
            }
        }
        for backup in saved {
            let target = &backup.target;
            // The provider may have taken a while. Repeat the local check at the write.
            self.restore_files(
                &target.cwd,
                &target.commit,
                &target.scope,
                &backup.mutating,
                cancel,
            )
            .await?;
        }
        Ok(())
    }
}

impl Target {
    async fn save_index(&self, id: uuid::Uuid) -> Result<Option<PathBuf>, VcsError> {
        let copy = self
            .index
            .with_file_name(format!("vanish-pre-rewind-{id}.index"));
        match copy_index(&self.index, &copy).await {
            Ok(()) => Ok(Some(copy)),
            Err(error) => {
                let _ = tokio::fs::remove_file(copy).await;
                if error.kind() == io::ErrorKind::NotFound
                    && matches!(tokio::fs::try_exists(&self.index).await, Ok(false))
                {
                    return Ok(None);
                }
                Err(unavailable(
                    &self.cwd,
                    format!("Could not save Git's index: {error}"),
                ))
            }
        }
    }
}

impl Backup {
    async fn restore_index(&self) -> io::Result<()> {
        let index = self.target.index.clone();
        let original = self.index_copy.clone();
        tokio::task::spawn_blocking(move || {
            let _lock = IndexLock::acquire(&index)?;
            match original {
                Some(copy) => std::fs::rename(copy, index),
                None => match std::fs::remove_file(index) {
                    Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
                    result => result,
                },
            }
        })
        .await?
    }
}
