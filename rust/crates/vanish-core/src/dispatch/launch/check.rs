//! What is asked of a project's repository around a launch: the early check of a new worktree,
//! the client's missing base branch, a child's repositories and a stale base ref.

use std::path::Path;

use serde_json::json;
use tokio_util::sync::CancellationToken;
use vanish_contracts::{
    CommandId, OrchestrationV2ThreadLaunchInput as ClientInput,
    OrchestrationV2ThreadLaunchInputWorkspaceStrategy as ClientStrategy, ProjectId,
};
use vanish_git::repo::detect_repository;
use vanish_git::sync::WorktreeBaseRemote;
use vanish_workspace::taskfolders::{Plan, TaskError, require_some_repository};

use super::{LaunchError, Launches, WorkspaceStrategy, branch, told};
use crate::model::{ProjectRecord, ReceiptStatus};

/// What `delegate_task` cannot choose past: more tracked repositories than a worktree gets by
/// default.
const DEFAULT_REPOSITORIES_MAX: usize = 8;

/// Where a new worktree starts when its recorded base is gone.
pub(super) struct Base {
    pub(super) start_ref: String,
    pub(super) base_ref_name: String,
}

/// `git worktree add` reads `-` as the previous checkout.
pub(super) fn previous_checkout(ref_name: &str) -> &str {
    if ref_name == "-" { "@{-1}" } else { ref_name }
}

impl Launches {
    pub(super) async fn current_branch(&self, cwd: &str) -> Option<String> {
        self.host
            .git()
            .checked_out_branch(Path::new(cwd), &CancellationToken::new())
            .await
            .ok()
            .flatten()
    }

    /// The task folder plan of a worktree, `None` for a project with one repository.
    pub(super) async fn plan(
        &self,
        project_id: &ProjectId,
        repositories: Option<Vec<String>>,
        uncapped: bool,
        discovered_optional: bool,
    ) -> Result<Option<Plan>, TaskError> {
        let folders = self.host.task_folders();
        let project_id = project_id.clone();
        blocking(move || {
            folders.plan(
                &project_id,
                repositories.as_deref(),
                uncapped,
                discovered_optional,
            )
        })
        .await
    }

    /// The early check of a new worktree's base ref and branch name; a launch otherwise accepts
    /// and reports these inside the thread.
    ///
    /// # Errors
    ///
    /// What the launch would fail with.
    pub async fn check_worktree_base(
        &self,
        project_id: &ProjectId,
        strategy: &WorkspaceStrategy,
        command_id: Option<&CommandId>,
    ) -> Result<(), LaunchError> {
        let WorkspaceStrategy::Worktree(strategy) = strategy else {
            return Ok(());
        };
        // A launch turns a Scratch worktree into a root one, and an accepted one is not asked again.
        if self.host.is_scratch_project(project_id).await {
            return Ok(());
        }
        if let Some(command_id) = command_id
            && let Ok(Some(receipt)) = self.dispatcher.receipt(command_id).await
            && receipt.status == ReceiptStatus::Accepted
        {
            return Ok(());
        }
        let Ok(Some(project)) = self.project(project_id).await else {
            return Ok(());
        };
        let cwd = Path::new(&project.workspace_root);
        let repositories = strategy
            .repositories
            .as_ref()
            .map(|items| items.iter().map(|item| item.path.clone()).collect());
        let plan = self
            .plan(project_id, repositories, false, false)
            .await
            .map_err(|error| LaunchError::new("provision-worktree", error.detail, None))?;
        // Each repository of a plain project folder starts from its own default branch.
        if plan.as_ref().is_some_and(|plan| !plan.project_is_repository) {
            return Ok(());
        }
        let refused = |operation, detail| Err(LaunchError::new(operation, detail, None));
        let place = format!("\"{}\" ({})", project.title, project.workspace_root);
        let git = self.host.git();
        let never = CancellationToken::new();
        match detect_repository(git.git(), cwd, &never).await {
            Ok(Some(_)) => {}
            Ok(None) => {
                return refused(
                    "ThreadLaunchNotRepositoryError",
                    format!("Project {place} is not a Git repository."),
                );
            }
            Err(_) => {
                return refused(
                    "ThreadLaunchRepositoryUnusableError",
                    format!(
                        "Git cannot use the repository of project {place}, so it cannot get a worktree. Check the repository's Git configuration, such as a core.worktree that points outside the project folder."
                    ),
                );
            }
        }
        let base_ref = strategy.base_ref.as_str();
        // `:/text` is a commit search, which cannot be asked for a commit type.
        let mut resolves = base_ref.starts_with(':')
            || git
                .has_commit(cwd, previous_checkout(base_ref), &never)
                .await
                .unwrap_or(true);
        let from_origin = strategy.start_from_origin == Some(true);
        if !resolves {
            resolves = self.base_resolves_in(cwd, base_ref, from_origin).await;
        }
        // A selected repository with the base starts there; the project folder falls back to its
        // default branch.
        for repository in plan.iter().flat_map(|plan| &plan.repositories) {
            if resolves {
                break;
            }
            let path = Path::new(&repository.path);
            resolves = match git
                .has_commit(path, previous_checkout(base_ref), &never)
                .await
            {
                Ok(true) => true,
                Ok(false) => self.base_resolves_in(path, base_ref, from_origin).await,
                Err(_) => true,
            };
        }
        if !resolves {
            return refused(
                "ThreadLaunchBaseRefError",
                base_ref_missing(&project, base_ref),
            );
        }
        let Some(wanted) = strategy.branch.as_deref() else {
            return Ok(());
        };
        let local = git
            .list_local_branch_names(cwd, &never)
            .await
            .unwrap_or_default();
        if local.iter().any(|name| name == wanted) {
            return refused(
                "ThreadLaunchBranchExistsError",
                format!(
                    "Branch \"{wanted}\" already exists in project \"{}\".",
                    project.title
                ),
            );
        }
        // Temporary names that collide are flattened, so only explicit names are refused.
        if branch::is_temporary(wanted) {
            return Ok(());
        }
        let under = |a: &str, b: &str| a.strip_prefix(b).is_some_and(|rest| rest.starts_with('/'));
        if let Some(other) = local
            .iter()
            .find(|name| under(name, wanted) || under(wanted, name))
        {
            return refused(
                "ThreadLaunchBranchConflictError",
                format!(
                    "Branch \"{wanted}\" cannot be created in project \"{}\": branch \"{other}\" exists.",
                    project.title
                ),
            );
        }
        Ok(())
    }

    /// The remote may still have the branch, or some ref of that name exists. A repository
    /// without any commit takes every base.
    async fn base_resolves_in(&self, repository: &Path, base_ref: &str, from_origin: bool) -> bool {
        let git = self.host.git();
        let never = CancellationToken::new();
        let asked = async {
            if from_origin {
                let remote = git
                    .resolve_worktree_base_remote(repository, base_ref, &never)
                    .await?;
                // The remote may have deleted the branch; ask it rather than trusting the name.
                if remote.is_some()
                    && git
                        .fetch_worktree_base_commit(repository, base_ref, remote, &never)
                        .await?
                        .is_some()
                {
                    return Ok(true);
                }
            }
            if git.has_ref_named(repository, base_ref, &never).await? {
                return Ok(true);
            }
            Ok::<_, vanish_git::DriverError>(
                !git.has_commit(repository, "HEAD", &never).await?,
            )
        };
        asked.await.unwrap_or(true)
    }

    /// A recorded base can outlive the ref it names: fall back to the remote's default branch,
    /// then to the checked-out commit.
    pub(super) async fn fallback_base(
        &self,
        cwd: &Path,
        remote_name: Option<String>,
        stop: &CancellationToken,
    ) -> Option<Base> {
        let git = self.host.git();
        if let Some(remote_name) = remote_name
            && let Ok(Some(default)) = git.resolve_default_branch_name(cwd, &remote_name, stop).await
        {
            let remote = WorktreeBaseRemote {
                remote_name: remote_name.clone(),
                branch_name: default.clone(),
            };
            match git
                .fetch_worktree_base_commit(cwd, &default, Some(remote), stop)
                .await
            {
                Ok(Some(found)) => {
                    return Some(Base {
                        start_ref: found.commit_sha,
                        base_ref_name: format!("refs/remotes/{}", found.remote_ref_name),
                    });
                }
                // A finished fetch that found no branch means its tracking ref is stale.
                Ok(None) => {}
                Err(_) => {
                    let tracking = format!("refs/remotes/{remote_name}/{default}");
                    if git.has_commit(cwd, &tracking, stop).await.ok()? {
                        return Some(Base {
                            start_ref: tracking.clone(),
                            base_ref_name: tracking,
                        });
                    }
                }
            }
        }
        let current = git.checked_out_branch(cwd, stop).await.ok()?;
        match current {
            Some(current) => Some(Base {
                start_ref: current.clone(),
                base_ref_name: current,
            }),
            None => git
                .has_commit(cwd, "HEAD", stop)
                .await
                .ok()?
                .then(|| Base {
                    start_ref: "HEAD".to_owned(),
                    base_ref_name: "HEAD".to_owned(),
                }),
        }
    }

    /// True only when the project's folder is known not to be a Git repository.
    pub async fn is_non_git_project(&self, project_id: &ProjectId) -> bool {
        let Ok(Some(project)) = self.project(project_id).await else {
            return false;
        };
        let git = self.host.git();
        matches!(
            detect_repository(
                git.git(),
                Path::new(&project.workspace_root),
                &CancellationToken::new()
            )
            .await,
            Ok(None)
        )
    }

    /// The strategy a client's launch runs with: a worktree without a base is for a plain folder
    /// with nothing to check out.
    ///
    /// # Errors
    ///
    /// When a base branch has to be chosen.
    pub async fn resolve_client_workspace_strategy(
        &self,
        input: &ClientInput,
    ) -> Result<WorkspaceStrategy, LaunchError> {
        let required = || {
            LaunchError::new(
                "ThreadLaunchBaseRefRequiredError",
                "Select a base branch before sending in New worktree mode.",
                None,
            )
        };
        let stored = |value: serde_json::Value| {
            serde_json::from_value::<WorkspaceStrategy>(value)
                .map_err(|error| LaunchError::new("resolve-project", error, None))
        };
        let strategy = match &input.workspace_strategy {
            ClientStrategy::Root(root) => return Ok(WorkspaceStrategy::Root(root.clone())),
            ClientStrategy::ExistingWorktree(existing) => {
                return Ok(WorkspaceStrategy::ExistingWorktree(existing.clone()));
            }
            ClientStrategy::Worktree(strategy) => strategy,
        };
        let with_base = |base_ref: &str| {
            let mut value = json!(strategy);
            if let Some(object) = value.as_object_mut() {
                object.remove("plainProjectBaseRef");
                object.insert("baseRef".to_owned(), json!(base_ref));
            }
            stored(value)
        };
        let selected = strategy
            .repositories
            .as_ref()
            .is_some_and(|repositories| !repositories.is_empty());
        let base_ref = strategy.base_ref.as_deref();
        let plain = strategy.plain_project_base_ref.as_deref();
        if let Some(base_ref) = base_ref
            && selected
        {
            return with_base(base_ref);
        }
        if self.is_non_git_project(&input.project_id).await {
            if !selected
                && matches!(
                    self.plan(&input.project_id, None, false, false).await,
                    Ok(None)
                )
            {
                return stored(json!({ "type": "root" }));
            }
            return with_base(base_ref.or(plain).unwrap_or("HEAD"));
        }
        if let Some(base_ref) = base_ref {
            return with_base(base_ref);
        }
        // An accepted launch resolved its base then; a retry only has to name one.
        let reuse = input.reuse_existing_thread == Some(true);
        let command_id = if reuse {
            CommandId::new(format!("{}:initial-message", input.command_id)).ok()
        } else {
            Some(input.command_id.clone())
        };
        let command_type = if reuse {
            "message.dispatch"
        } else {
            "thread.create"
        };
        if let Some(command_id) = command_id
            && let Ok(Some(receipt)) = self.dispatcher.receipt(&command_id).await
            && receipt.status == ReceiptStatus::Accepted
            && receipt.command_type == command_type
            && (input.thread_id.is_none() || receipt.thread_id == input.thread_id)
        {
            return with_base(plain.unwrap_or("HEAD"));
        }
        Err(required())
    }

    /// The repositories a worktree child gets in a project with several: those of the task folder
    /// at `parent_worktree_path`, else every one, since an agent cannot choose them. `None` leaves
    /// the launch's own choice.
    ///
    /// # Errors
    ///
    /// When that would leave none of them.
    pub async fn child_worktree_repositories(
        &self,
        project_id: &ProjectId,
        parent_worktree_path: Option<&str>,
    ) -> Result<Option<Vec<String>>, LaunchError> {
        let failed =
            |error: TaskError| LaunchError::new("provision-worktree", error.detail, None);
        let parent = match parent_worktree_path {
            Some(path) => {
                let folders = self.host.task_folders();
                let path = path.to_owned();
                blocking(move || folders.find(&path)).await.map_err(failed)?
            }
            None => None,
        };
        if let Some(parent) = parent {
            let repositories: Vec<String> = parent
                .repositories
                .into_iter()
                .map(|repository| repository.repository_path)
                .collect();
            let plan = self
                .plan(project_id, Some(repositories.clone()), false, false)
                .await
                .map_err(failed)?;
            require_some_repository(plan.as_ref()).map_err(failed)?;
            return Ok(Some(repositories));
        }
        let plan = self
            .plan(project_id, None, true, false)
            .await
            .map_err(failed)?;
        require_some_repository(plan.as_ref()).map_err(failed)?;
        // Past the cap the launch's own choice would take none. A layout command picks its own
        // checkouts from an empty choice, so it keeps that.
        Ok(plan
            .filter(|plan| {
                !plan.lays_out_folder && plan.repositories.len() > DEFAULT_REPOSITORIES_MAX
            })
            .map(|plan| {
                plan.repositories
                    .into_iter()
                    .map(|repository| repository.path)
                    .collect()
            }))
    }
}

pub(super) fn base_ref_missing(project: &ProjectRecord, base_ref: &str) -> String {
    format!(
        "Base ref \"{base_ref}\" does not resolve to a commit in project \"{}\" ({}).",
        project.title, project.workspace_root
    )
}

/// Task folders block on Git and on the store.
pub(super) async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    match tokio::task::spawn_blocking(work).await {
        Ok(value) => value,
        Err(error) => std::panic::resume_unwind(error.into_panic()),
    }
}
