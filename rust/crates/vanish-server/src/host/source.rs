//! What Git status, reviews and commits ask of the rest of the server.

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use tokio::runtime::Handle;
use tokio_util::sync::CancellationToken;
use vanish_contracts::{ProjectId, ThreadId};
use vanish_core::model::{Error, ProjectRecord, SettingsSource as _};
use vanish_git::branches::CreateRefInput;
use vanish_git::broadcaster::Broadcaster;
use vanish_git::checkout_guard::{
    CheckoutThread, busy_checkout_error, busy_threads_in_checkout, same_checkout_path,
};
use vanish_git::push::PushState;
use vanish_git::repo::detect_repository;
use vanish_git::review::{BaseBranches, ComparisonBase, ProtectedPaths, Reviewer};
use vanish_git::stacked::{
    CheckoutStatus, CommitMessageRequest, GeneratedCommitMessage, StackedError, StackedHost,
};
use vanish_git::status::{
    AutoPull, ChangeRequestLookup, FoundChangeRequest, LocalOptions, RemoteOptions,
    SourceControlProviderInfo, Status, StatusError, StatusHost, StatusWorkflow, auto_pull_blocker,
};
use vanish_git::{CommitDriver, DriverError, Git, GitCommandError, GitDriver};
use vanish_github::Providers as SourceProviders;
use vanish_github::source::SourceControl;
use vanish_workspace::lease::{Lease, Leases};
use vanish_workspace::paths;
use vanish_workspace::taskfolders::TaskFolders;

use super::records::{Records, project_settings};
use super::texts::Texts;
use crate::background::Background;
use crate::disk::Disk;
use crate::rpc::blocking;

/// Give a push mirror time to catch up. Read only on a user-initiated comparison.
const MIRROR_GRACE: Duration = Duration::from_secs(90);

/// Git and the source control providers for project checkouts.
pub(crate) struct Source {
    pub(crate) broadcaster: Broadcaster<GitHost>,
    pub(crate) control: SourceControl,
    pub(crate) commits: CommitDriver,
    pub(crate) reviewer: Reviewer<Bases>,
    pub(crate) host: Arc<GitHost>,
}

impl Source {
    pub(crate) fn new(
        services: SourceProviders,
        disk: &Disk,
        records: &Records,
        background: Arc<Background>,
        state_dir: &Path,
        secrets_dir: &Path,
    ) -> Self {
        let control = SourceControl::new(services, disk.git.clone(), disk.driver.clone());
        let host = Arc::new(GitHost {
            records: records.clone(),
            background,
            control: control.clone(),
            driver: disk.driver.clone(),
            status: disk.status.clone(),
            leases: disk.leases.clone(),
            git: disk.git.clone(),
            task_folders: Arc::clone(&disk.task_folders),
            pushes: Mutex::default(),
        });
        let commits = CommitDriver::new(disk.git.clone());
        Self {
            broadcaster: Broadcaster::new(StatusWorkflow::new(
                disk.status.clone(),
                Arc::clone(&host),
            )),
            control,
            reviewer: Reviewer::new(
                commits.clone(),
                Bases(disk.status.clone()),
                ProtectedPaths {
                    state_dir: state_dir.to_owned(),
                    secrets_dir: secrets_dir.to_owned(),
                },
            ),
            commits,
            host,
        }
    }

    /// Pulls the checkout of a project when it is behind and nothing stands in the way.
    pub(crate) async fn pull_project(&self, root: &str) -> Result<ProjectPull, StatusError> {
        let cwd = Path::new(root);
        let options = RemoteOptions {
            without_ahead_of_default: true,
            await_fetch: true,
            ..RemoteOptions::default()
        };
        let cancel = CancellationToken::new();
        let remote = self
            .host
            .status
            .remote_details(cwd, &options, &cancel)
            .await?;
        if !remote.is_repo {
            return Ok(ProjectPull::NoRepository);
        }
        let can_pull = remote.is_default_branch
            && remote.has_upstream
            && remote.ahead_count == 0
            && remote.behind_count > 0;
        let Some(branch) = remote.branch.filter(|_| can_pull) else {
            return Ok(ProjectPull::NotNeeded);
        };
        match self.host.auto_pull_default_branch(cwd, &branch).await? {
            AutoPull::Pulled => {
                self.broadcaster.refresh_after_checkout(root).await;
                Ok(ProjectPull::Pulled)
            }
            _ => Ok(ProjectPull::NotNeeded),
        }
    }

    pub(crate) fn shutdown(&self) {
        self.broadcaster.shutdown();
        self.broadcaster.workflow().status().shutdown();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProjectPull {
    Pulled,
    NotNeeded,
    NoRepository,
}

pub(crate) struct Bases(Status);

impl BaseBranches for Bases {
    async fn comparison_base(
        &self,
        cwd: &Path,
        branch: &str,
        cancel: &CancellationToken,
    ) -> Result<Option<ComparisonBase>, DriverError> {
        let base = self.0.review_base(cwd, branch, cancel).await?;
        Ok(base.map(|(base_ref, comparison_ref)| ComparisonBase {
            base_ref,
            comparison_ref,
        }))
    }
}

pub(crate) struct GitHost {
    records: Records,
    background: Arc<Background>,
    control: SourceControl,
    driver: GitDriver,
    status: Status,
    leases: Leases,
    git: Git,
    task_folders: Arc<TaskFolders>,
    pushes: Mutex<VecDeque<(PathBuf, Instant)>>,
}

/// A thread whose agent is at work.
struct Working {
    id: String,
    title: String,
    project_id: String,
    worktree: Option<String>,
}

fn real(path: &str) -> String {
    // Touching a network path from Windows signs in to its host, so those stay as written.
    if paths::is_network_path(path) {
        return path.to_owned();
    }
    paths::real_path(path).unwrap_or_else(|_| path.to_owned())
}

fn same_any(path: &str, folders: &[String]) -> bool {
    folders
        .iter()
        .any(|folder| same_checkout_path(path, folder))
}

impl GitHost {
    async fn working(&self) -> Result<Vec<Working>, Error> {
        self.records
            .store
            .read(|conn| {
                let mut statement = conn.prepare_cached(
                    "SELECT DISTINCT threads.id, json_extract(threads.body, '$.title'),
                            threads.project_id, threads.worktree
                     FROM runs JOIN threads ON threads.id = runs.thread_id
                     WHERE runs.status IN ('preparing', 'starting', 'running', 'waiting')
                       AND threads.deleted_at IS NULL",
                )?;
                let rows = statement.query_map([], |row| {
                    Ok(Working {
                        id: row.get(0)?,
                        title: row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                        project_id: row.get(2)?,
                        worktree: row.get(3)?,
                    })
                })?;
                Ok(rows.collect::<Result<_, _>>()?)
            })
            .await
    }

    /// The repository `cwd` is in.
    pub(crate) async fn root(&self, cwd: &str) -> Option<String> {
        detect_repository(&self.git, Path::new(cwd), &CancellationToken::new())
            .await
            .ok()
            .flatten()
            .map(|repository| repository.root_path)
    }

    /// Keeps turns, pushes and removals off the checkout while its branch changes.
    pub(crate) async fn checkout_lease(&self, cwd: &str) -> Lease {
        let root = self.root(cwd).await.unwrap_or_else(|| cwd.to_owned());
        let leases = self.leases.clone();
        blocking(move || leases.git_checkout(&root)).await
    }

    pub(crate) async fn action_lease(&self, cwd: &str) -> Lease {
        let root = self.root(cwd).await.unwrap_or_else(|| cwd.to_owned());
        let leases = self.leases.clone();
        blocking(move || leases.git_action(&root)).await
    }

    pub(crate) async fn snapshot(&self, mut folders: Vec<String>) -> Result<Lease, String> {
        let cwd = folders
            .first()
            .cloned()
            .ok_or("The checkout is unavailable.")?;
        let mut roots = Vec::new();
        for folder in &folders {
            if let Some(root) = self.root(folder).await {
                roots.push(root);
            }
        }
        folders.extend(roots);
        folders.sort_unstable();
        folders.dedup();
        let leases = self.leases.clone();
        let (lease, roots) = blocking(move || (leases.try_snapshot(&folders), folders)).await;
        let lease = lease.ok_or("A checkout is busy. Wait for it to finish or use a separate worktree, then move again.")?;
        let unknown = |error: Error| {
            tracing::warn!(%error, "could not check for other writers before a move");
            "Could not check which chats are working in this checkout. Try again."
        };
        let working = self.working().await.map_err(unknown)?;
        if !working.is_empty() {
            let projects = self.records.projects().await.map_err(unknown)?;
            self.check_idle("MoveGit", &cwd, roots, working, projects)
                .await
                .map_err(|error| error.detail)?;
        }
        Ok(lease)
    }

    /// Switching a shared checkout's branch moves every thread working in it, mid-turn included.
    pub(crate) async fn assert_idle(
        &self,
        operation: &'static str,
        cwd: &str,
    ) -> Result<(), GitCommandError> {
        let working = self.working().await.unwrap_or_else(|error| {
            tracing::warn!(%error, "could not see which chats are working");
            Vec::new()
        });
        if working.is_empty() {
            return Ok(());
        }
        let projects = self.records.projects().await.unwrap_or_default();
        let roots = self.root(cwd).await.into_iter().collect();
        self.check_idle(operation, cwd, roots, working, projects)
            .await
    }

    async fn check_idle(
        &self,
        operation: &'static str,
        cwd: &str,
        roots: Vec<String>,
        working: Vec<Working>,
        projects: Vec<ProjectRecord>,
    ) -> Result<(), GitCommandError> {
        let look = Look {
            git: self.git.clone(),
            runtime: Handle::current(),
            home: self.records.home_text(),
        };
        let task_folders = Arc::clone(&self.task_folders);
        let cwd = cwd.to_owned();
        blocking(move || {
            let roots = distinct(roots.into_iter().flat_map(|root| [real(&root), root]));
            let checkouts = distinct([cwd.clone(), real(&cwd)].into_iter().chain(roots.clone()));
            let mut places = checkouts.clone();
            for checkout in &checkouts {
                // A thread in a task folder records its project folder, beside or above each
                // checkout.
                if let Ok(Some(folder)) = task_folders.find(checkout) {
                    places.push(real(&folder.project_path));
                    places.push(folder.project_path);
                }
            }
            for worktree in working.iter().filter_map(|thread| thread.worktree.as_ref()) {
                if same_any(worktree, &places) {
                    continue;
                }
                let resolved = real(worktree);
                if same_any(&resolved, &places) || look.shares_repository(&resolved, &roots) {
                    places.push(worktree.clone());
                }
            }
            let local: HashSet<&str> = working
                .iter()
                .filter(|thread| thread.worktree.is_none())
                .map(|thread| thread.project_id.as_str())
                .collect();
            let here: HashSet<&str> = projects
                .iter()
                .filter(|project| local.contains(project.project_id.as_str()))
                .filter(|project| {
                    let folders = std::iter::once(project.workspace_root.clone()).chain(
                        project
                            .tracked_folders
                            .iter()
                            .map(|folder| folder.path.clone()),
                    );
                    look.is_here(
                        &project.workspace_root,
                        folders.collect(),
                        &project.tracked_folders,
                        &checkouts,
                        &roots,
                    )
                })
                .map(|project| project.project_id.as_str())
                .collect();
            let threads: Vec<CheckoutThread<'_>> = working
                .iter()
                .map(|thread| CheckoutThread {
                    id: &thread.id,
                    title: &thread.title,
                    project_id: &thread.project_id,
                    worktree_path: thread.worktree.as_deref(),
                })
                .collect();
            let places: Vec<&str> = places.iter().map(String::as_str).collect();
            let busy = busy_threads_in_checkout(&places, &here, &threads);
            match busy_checkout_error(operation, Path::new(&cwd), &busy) {
                Some(error) => Err(error),
                None => Ok(()),
            }
        })
        .await
    }
}

fn distinct(paths: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = Vec::new();
    for path in paths {
        if !seen.contains(&path) {
            seen.push(path);
        }
    }
    seen
}

/// Looks at folders from a thread that may wait.
struct Look {
    git: Git,
    runtime: Handle,
    home: String,
}

impl Look {
    fn shares_repository(&self, folder: &str, roots: &[String]) -> bool {
        let inside =
            |root: &String| paths::is_within(root, folder) && !same_checkout_path(folder, root);
        if !roots.iter().any(inside) {
            return false;
        }
        let found = self.runtime.block_on(detect_repository(
            &self.git,
            Path::new(folder),
            &CancellationToken::new(),
        ));
        let Ok(Some(repository)) = found else {
            return false;
        };
        same_any(&repository.root_path, roots) || same_any(&real(&repository.root_path), roots)
    }

    fn is_here(
        &self,
        workspace_root: &str,
        folders: Vec<String>,
        tracked: &[vanish_contracts::ProjectTrackedFolder],
        checkouts: &[String],
        roots: &[String],
    ) -> bool {
        if folders.iter().any(|folder| same_any(folder, checkouts)) {
            return true;
        }
        let resolved: Vec<String> = folders.iter().map(|folder| real(folder)).collect();
        if resolved.iter().any(|folder| same_any(folder, checkouts)) {
            return true;
        }
        let within_project = |root: &String| {
            [workspace_root, resolved[0].as_str()]
                .iter()
                .any(|project| {
                    paths::is_within(project, root) && !same_checkout_path(root, project)
                })
        };
        // A repository cloned into the project a moment ago is not on record yet.
        if roots.iter().any(within_project) {
            let discovered = vanish_workspace::folders::discover(workspace_root, &self.home);
            let live = vanish_workspace::folders::merge(discovered, tracked);
            if live.iter().any(|folder| {
                same_any(&folder.path, checkouts) || same_any(&real(&folder.path), checkouts)
            }) {
                return true;
            }
        }
        resolved
            .iter()
            .any(|folder| self.shares_repository(folder, roots))
    }
}

impl StatusHost for GitHost {
    async fn should_poll(&self, cwd: &Path) -> bool {
        let settings = self.records.settings.settings();
        self.background
            .wants_git_status(&settings, &cwd.to_string_lossy())
    }

    async fn auto_pull_enabled(&self, cwd: &Path) -> bool {
        let root = cwd.to_string_lossy();
        let projects = self.records.projects().await.unwrap_or_default();
        let Some(project) = projects
            .iter()
            .find(|project| project.workspace_root == root)
        else {
            return false;
        };
        let settings = self.records.settings.settings();
        project_settings(&settings, &project.project_id)
            .and_then(|project| project.default_auto_pull)
            .unwrap_or(settings.default_auto_pull)
    }

    async fn source_control_provider(&self, cwd: &Path) -> Option<SourceControlProviderInfo> {
        self.control.provider(cwd).await
    }

    async fn change_request(
        &self,
        cwd: &Path,
        lookup: ChangeRequestLookup<'_>,
    ) -> FoundChangeRequest {
        self.control.change_request(cwd, lookup).await
    }

    fn invalidate_change_requests(&self, cwd: &Path) {
        self.control.forget_branches(cwd);
    }

    async fn auto_pull_default_branch(
        &self,
        cwd: &Path,
        branch: &str,
    ) -> Result<AutoPull, StatusError> {
        let cancel = CancellationToken::new();
        let _lease = self.checkout_lease(&cwd.to_string_lossy()).await;
        if let Some(blocker) = auto_pull_blocker(&self.status, cwd, branch, &cancel).await? {
            return Ok(blocker);
        }
        match self.driver.pull_current_branch(cwd, &cancel).await {
            Ok(_) => Ok(AutoPull::Pulled),
            Err(error) => Err(StatusError::Git(Box::new(
                error.command_error().cloned().unwrap_or_else(|| {
                    GitCommandError::new("GitVcsDriver.pullCurrentBranch", cwd, error.detail())
                }),
            ))),
        }
    }
}

/// One commit and push asked for by a person.
pub(crate) struct Stacked<'a> {
    pub(crate) host: &'a GitHost,
    pub(crate) broadcaster: &'a Broadcaster<GitHost>,
    pub(crate) texts: &'a Texts,
    pub(crate) cwd: String,
}

fn refused(operation: &'static str, cwd: &Path, detail: &str) -> StackedError {
    StackedError::Manager {
        operation,
        cwd: cwd.to_string_lossy().into_owned(),
        detail: detail.to_owned(),
    }
}

fn git_failed(error: GitCommandError) -> StackedError {
    StackedError::Driver(error.into())
}

impl StackedHost for Stacked<'_> {
    async fn status(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<CheckoutStatus, StackedError> {
        let options = LocalOptions {
            without_numstat: true,
            ..LocalOptions::default()
        };
        let details = self.host.status.local_details(cwd, &options, cancel).await;
        let details = details.map_err(git_failed)?;
        Ok(CheckoutStatus {
            branch: details.branch,
        })
    }

    async fn push_state(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<PushState, StackedError> {
        let status = &self.host.status;
        let options = RemoteOptions {
            await_fetch: true,
            // Zero commits ahead means nothing to push, so a failed count must not look like it.
            require_divergence: true,
            ..RemoteOptions::default()
        };
        let details = status.remote_details(cwd, &options, cancel).await;
        let details = details.map_err(git_failed)?;
        let has_comparable_base = match &details.branch {
            Some(branch) => status
                .review_base(cwd, branch, cancel)
                .await
                .ok()
                .flatten()
                .is_some(),
            None => false,
        };
        Ok(PushState {
            branch: details.branch,
            has_upstream: details.has_upstream,
            upstream_ref: details.upstream_ref,
            ahead_count: details.ahead_count,
            behind_count: details.behind_count,
            has_comparable_base,
        })
    }

    async fn generate_commit_message(
        &self,
        request: CommitMessageRequest<'_>,
        cancel: &CancellationToken,
    ) -> Result<GeneratedCommitMessage, StackedError> {
        let records = &self.host.records;
        let thread = match request.thread_id.and_then(|id| ThreadId::new(id).ok()) {
            Some(id) => records.thread(&id).await.ok().flatten(),
            None => None,
        };
        let project = match (&thread, request.project_id) {
            (Some(thread), _) => Some(thread.project_id.clone()),
            (None, Some(id)) => ProjectId::new(id).ok(),
            (None, None) => {
                let root = request.cwd.to_string_lossy();
                let projects = records.projects().await.unwrap_or_default();
                let here = projects
                    .into_iter()
                    .find(|project| project.workspace_root == root);
                here.map(|project| project.project_id)
            }
        };
        let chat = thread.as_ref().map(|thread| &thread.model_selection);
        tokio::select! {
            message = self.texts.commit_message(&request, project.as_ref(), chat) => message,
            () = cancel.cancelled() => Err(refused(
                "GitManager.runStackedAction",
                request.cwd,
                "The commit was cancelled.",
            )),
        }
    }

    async fn local_branch_names(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<Vec<String>, StackedError> {
        Ok(self
            .host
            .driver
            .list_local_branch_names(cwd, cancel)
            .await?)
    }

    async fn create_and_switch(
        &self,
        cwd: &Path,
        branch: &str,
        start_point: &str,
        cancel: &CancellationToken,
    ) -> Result<(), StackedError> {
        let input = CreateRefInput {
            cwd: cwd.to_owned(),
            ref_name: branch.to_owned(),
            switch_ref: true,
            start_point: Some(start_point.to_owned()),
        };
        self.host.driver.create_ref(&input, cancel).await?;
        Ok(())
    }

    async fn lease_local_changes(&self, cwd: &Path) -> Box<dyn Send> {
        let leases = self.host.leases.clone();
        let cwd = cwd.to_string_lossy().into_owned();
        Box::new(blocking(move || leases.local_changes(&cwd)).await)
    }

    async fn before_checkout(&self) -> Result<(), StackedError> {
        self.host
            .assert_idle("GitWorkflowService.runStackedAction", &self.cwd)
            .await
            .map_err(git_failed)
    }

    async fn after_push(&self, cwd: &Path) {
        self.host.control.forget_branches(cwd);
        if let Ok(common) = self
            .host
            .driver
            .common_dir(cwd, &CancellationToken::new())
            .await
        {
            self.host.pushed(common);
        }
    }

    async fn invalidate_status(&self, cwd: &Path) {
        self.broadcaster.workflow().invalidate_status(cwd).await;
    }
}

impl GitHost {
    fn pushed(&self, common: PathBuf) {
        let mut pushes = self.pushes.lock().unwrap_or_else(PoisonError::into_inner);
        pushes.retain(|(path, at)| *path != common && at.elapsed() < MIRROR_GRACE);
        pushes.truncate(63);
        pushes.push_front((common, Instant::now()));
    }

    pub(crate) fn forget_push(&self, common: &Path) {
        self.pushes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|(path, _)| path != common);
    }

    pub(crate) fn push_grace_ms(&self, common: &Path) -> u64 {
        let pushes = self.pushes.lock().unwrap_or_else(PoisonError::into_inner);
        pushes
            .iter()
            .find(|(path, _)| path == common)
            .map_or(0, |(_, at)| {
                u64::try_from(MIRROR_GRACE.saturating_sub(at.elapsed()).as_millis())
                    .unwrap_or_default()
            })
    }

    /// For deletion decisions only a fresh answer from the primary is evidence.
    pub(crate) async fn verified_branch_pull_request(
        &self,
        cwd: &Path,
        lookup: &ChangeRequestLookup<'_>,
    ) -> Option<vanish_github::pull::PullRequest> {
        self.control.verified_branch_pull_request(cwd, lookup).await
    }

    /// The repository a folder is a clone of.
    pub(crate) async fn repository(&self, cwd: &Path) -> Option<vanish_github::repo::Locator> {
        self.control.repository(cwd, None).await
    }

    pub(crate) async fn changed(&self, cwd: &Path) {
        self.status
            .invalidate_repository(cwd, &CancellationToken::new())
            .await;
    }
}
