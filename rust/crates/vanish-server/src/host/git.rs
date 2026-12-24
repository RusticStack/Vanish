//! `vanish-git` as `vanish-workspace` asks for it: from threads that may wait.

use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use tokio::runtime::Handle;
use tokio_util::sync::CancellationToken;
use vanish_contracts::WorktreeSubmodules;
use vanish_core::model::SettingsSource as _;
use vanish_git::branches::{DeleteBranchInput, RenameBranchInput};
use vanish_git::sync::WorktreeBaseRemote;
use vanish_git::worktree::{
    CreateWorktreeInput, CreateWorktreeOptions, RemoveWorktreeInput, SubmoduleMode,
    WorktreeProgress,
};
use vanish_git::{DriverError, Git, GitCommand, GitDriver, GitFailureReason};
use vanish_workspace::git::GitRequest;
use vanish_workspace::taskfolders::{Claimed, Failure, NewWorktree, Worktrees};
use vanish_workspace::types::Cancel;

use super::records::Records;

/// Runs plain commands for listings and searches.
pub(crate) struct Runner {
    pub(crate) git: Git,
    pub(crate) runtime: Handle,
}

impl vanish_workspace::git::Git for Runner {
    fn run(&self, request: &GitRequest<'_>, stdout: &mut dyn FnMut(&[u8])) -> io::Result<i32> {
        // The sink stays on this thread; the command runs as a task and hands its output over.
        let (sender, mut chunks) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
        let command = GitCommand::new("Workspace.git", request.cwd)
            .args(request.args)
            .stdin(request.stdin)
            .timeout(request.timeout)
            .max_output(0)
            .allow_failure();
        let git = self.git.clone();
        let running = self.runtime.spawn(async move {
            let mut sink = |stream: vanish_git::error::OutputStream, chunk: &[u8]| {
                if stream == vanish_git::error::OutputStream::Stdout {
                    let _ = sender.send(chunk.to_vec());
                }
            };
            git.run_streaming(command, &mut sink, &CancellationToken::new())
                .await
        });
        while let Some(chunk) = chunks.blocking_recv() {
            stdout(&chunk);
        }
        match self.runtime.block_on(running) {
            Ok(Ok(output)) => Ok(output.exit_code),
            Ok(Err(error)) => Err(io::Error::other(error)),
            Err(error) => Err(io::Error::other(error)),
        }
    }
}

fn failure(error: &DriverError) -> Failure {
    let reason = error.command_error().and_then(|error| error.reason);
    Failure {
        detail: error.detail(),
        branch_refused: reason == Some(GitFailureReason::BranchAlreadyExists),
    }
}

/// Makes and removes the worktrees of task folders.
pub(crate) struct Checkouts {
    pub(crate) driver: GitDriver,
    pub(crate) records: Records,
    pub(crate) runtime: Handle,
}

impl Checkouts {
    fn wait<T>(&self, work: impl Future<Output = Result<T, DriverError>>) -> Result<T, Failure> {
        self.runtime.block_on(work).map_err(|error| failure(&error))
    }

    fn options(&self) -> CreateWorktreeOptions {
        let settings = self.records.settings.settings();
        CreateWorktreeOptions {
            worktrees_directory: settings.worktrees_directory.clone(),
            submodules: settings.worktree_submodules.map(submodules),
            ..CreateWorktreeOptions::default()
        }
    }
}

pub(crate) fn submodules(mode: WorktreeSubmodules) -> SubmoduleMode {
    match mode {
        WorktreeSubmodules::Recursive => SubmoduleMode::Recursive,
        WorktreeSubmodules::TopLevel => SubmoduleMode::TopLevel,
        WorktreeSubmodules::None => SubmoduleMode::None,
    }
}

fn never() -> CancellationToken {
    CancellationToken::new()
}

impl Worktrees for Checkouts {
    fn has_commit(&self, cwd: &str, ref_name: &str) -> Result<bool, Failure> {
        self.wait(self.driver.has_commit(Path::new(cwd), ref_name, &never()))
    }

    fn remote_exists(&self, cwd: &str, remote: &str) -> Result<bool, Failure> {
        self.wait(self.driver.remote_exists(Path::new(cwd), remote, &never()))
    }

    fn remote_branch_exists(&self, cwd: &str, remote: &str, branch: &str) -> Result<bool, Failure> {
        self.wait(
            self.driver
                .remote_branch_exists(Path::new(cwd), remote, branch, &never()),
        )
    }

    fn fetch_base_commit(
        &self,
        cwd: &str,
        ref_name: &str,
        from: Option<(&str, &str)>,
    ) -> Result<Option<(String, String)>, Failure> {
        let remote = from.map(|(remote, branch)| WorktreeBaseRemote {
            remote_name: remote.to_owned(),
            branch_name: branch.to_owned(),
        });
        let commit = self.wait(self.driver.fetch_worktree_base_commit(
            Path::new(cwd),
            ref_name,
            remote,
            &never(),
        ))?;
        Ok(commit.map(|commit| (commit.commit_sha, commit.remote_ref_name)))
    }

    fn default_branch(&self, cwd: &str, remote: &str) -> Option<String> {
        self.wait(
            self.driver
                .resolve_default_branch_name(Path::new(cwd), remote, &never()),
        )
        .ok()
        .flatten()
    }

    fn current_branch(&self, cwd: &str) -> Option<String> {
        self.wait(self.driver.checked_out_branch(Path::new(cwd), &never()))
            .ok()
            .flatten()
    }

    fn local_branches(&self, cwd: &str) -> Result<Vec<String>, Failure> {
        self.wait(
            self.driver
                .list_local_branch_names(Path::new(cwd), &never()),
        )
    }

    fn create_worktree(
        &self,
        request: &NewWorktree<'_>,
        cancel: &Cancel,
        progress: &mut dyn FnMut(Claimed),
    ) -> Result<(), Failure> {
        let (sender, mut steps) = tokio::sync::mpsc::unbounded_channel();
        let mut options = self.options();
        options.progress = Some(Arc::new(move |step| {
            let claimed = match step {
                WorktreeProgress::BranchCreated => Claimed::Branch,
                WorktreeProgress::Claimed(_) => Claimed::Worktree,
                _ => return,
            };
            let _ = sender.send(claimed);
        }));
        let input = CreateWorktreeInput {
            cwd: request.repository.into(),
            ref_name: request.ref_name.to_owned(),
            new_ref_name: request.new_ref_name.map(str::to_owned),
            base_ref_name: request.base_ref_name.map(str::to_owned),
            path: Some(request.path.to_owned()),
        };
        let stop = never();
        let result = self.runtime.block_on(async {
            let creating = self.driver.create_worktree(&input, &options, &stop);
            tokio::pin!(creating);
            loop {
                tokio::select! {
                    biased;
                    Some(step) = steps.recv() => progress(step),
                    result = &mut creating => break result,
                    // The flag cannot wake anybody, so it is looked at while a checkout runs.
                    () = tokio::time::sleep(Duration::from_millis(100)),
                        if !stop.is_cancelled() && cancel.is_cancelled() => stop.cancel(),
                    () = tokio::time::sleep(Duration::from_millis(100)),
                        if !cancel.is_cancelled() => {}
                }
            }
        });
        while let Ok(step) = steps.try_recv() {
            progress(step);
        }
        result.map(drop).map_err(|error| failure(&error))
    }

    fn remove_worktree(
        &self,
        cwd: &str,
        path: &str,
        force: bool,
        allow_untracked: bool,
    ) -> Result<(), Failure> {
        let input = RemoveWorktreeInput {
            cwd: cwd.into(),
            path: path.to_owned(),
            force,
            allow_untracked,
        };
        self.wait(self.driver.remove_worktree(&input, &never()))
    }

    fn delete_branch(&self, cwd: &str, branch: &str) -> Result<(), Failure> {
        let input = DeleteBranchInput {
            cwd: cwd.into(),
            ref_name: branch.to_owned(),
            force: true,
        };
        self.wait(self.driver.delete_local_branch(&input, &never()))
    }

    fn prune_worktrees(&self, cwd: &str) -> Result<(), Failure> {
        self.wait(self.driver.prune_worktrees(Path::new(cwd), &never()))
    }

    fn rename_branch(&self, cwd: &str, old: &str, new: &str) -> Result<(), Failure> {
        let input = RenameBranchInput {
            cwd: cwd.into(),
            old_branch: old.to_owned(),
            new_branch: new.to_owned(),
            exact_name: true,
        };
        self.wait(self.driver.rename_branch(&input, &never()))
            .map(drop)
    }

    fn primary_remote(&self, cwd: &str) -> Option<String> {
        self.wait(
            self.driver
                .find_primary_remote_name(Path::new(cwd), &never()),
        )
        .ok()
        .flatten()
    }

    fn published_branch_ref(&self, cwd: &str, branch: &str) -> Result<Option<String>, Failure> {
        self.wait(
            self.driver
                .resolve_published_branch_ref(Path::new(cwd), branch, &never()),
        )
    }

    fn remote_tracking_commit(
        &self,
        cwd: &str,
        ref_name: &str,
        remote: &str,
    ) -> Result<String, Failure> {
        self.wait(self.driver.resolve_remote_tracking_commit(
            Path::new(cwd),
            ref_name,
            remote,
            &never(),
        ))
        .map(|commit| commit.commit_sha)
    }

    fn update_submodules(&self, _repository: &str, worktree: &str) -> Result<(), Failure> {
        let setting = self.options().submodules;
        self.wait(self.driver.update_worktree_submodules(
            Path::new(worktree),
            setting,
            None,
            &never(),
        ))
    }
}
