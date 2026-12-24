//! Git worktrees of a project, and the move of the calling chat into a new one
//! (`toolkits/worktree`, `WorktreeMcpService.ts`).

use std::path::Path;
use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};
use tokio::runtime::Handle;
use tokio_util::sync::CancellationToken;
use vanish_contracts::{
    OrchestrationV2DomainEvent as Event, OrchestrationV2RunStatus as RunStatus,
    OrchestrationV2ThreadShell as Shell, ProjectId, ThreadId, WorktreeMcpFailureCode as Code,
    WorktreeMcpHandoffInput, WorktreeSubmodules,
};
use vanish_core::dispatch::launch::{MayRun, SetupScriptRequest};
use vanish_core::model::ProjectRecord;
use vanish_core::read;
use vanish_core::threads::Threads;
use vanish_git::branches::DeleteBranchInput;
use vanish_git::refs::{ListRefsInput, RefKind};
use vanish_git::worktree::{
    CreateWorktreeInput, CreateWorktreeOptions, RemoveWorktreeInput, SubmoduleMode,
};
use vanish_git::{DriverError, GitDriver, HookPolicy};
use vanish_workspace::taskfolders::{
    Create, Plan, ProjectCommands, Remove, TaskFolders, left_out_detail, require_some_repository,
};
use vanish_workspace::types::Cancel;

use super::Answer;
use crate::caller::{Call, command, has_full_access};
use crate::error::{Failure, ToolError, dispatch_failure};
use crate::ids::{encoded, uuid};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ListInput {
    thread_id: Option<ThreadId>,
    query: Option<String>,
    cursor: Option<usize>,
    limit: Option<usize>,
    ref_kind: Option<RefKind>,
    include_matching_remote_refs: Option<bool>,
}

fn failure(code: Code, message: impl Into<String>) -> ToolError {
    let message: String = message.into();
    ToolError::Json(json!({
        "_tag": "WorktreeMcpFailure",
        "code": code,
        "message": message,
    }))
}

fn invalid(message: impl Into<String>) -> ToolError {
    failure(Code::InvalidRequest, message)
}

fn failed(what: &str, why: impl std::fmt::Display) -> ToolError {
    failure(Code::OperationFailed, format!("{what}: {why}"))
}

fn attached(thread: &ThreadId, worktree: &str) -> ToolError {
    failure(
        Code::AlreadyInWorktree,
        format!("Thread '{thread}' is already attached to worktree '{worktree}'."),
    )
}

/// Whether the chat may run the project's own commands, asked when each one's turn comes.
#[derive(Clone)]
struct Permission {
    threads: Threads,
    thread: ThreadId,
}

impl Permission {
    async fn given(&self) -> bool {
        let thread = self.thread.clone();
        let store = &self.threads.env().store;
        let shell = store
            .read(move |conn| read::thread_shell(conn, &thread))
            .await;
        // A chat that cannot be read might have fewer rights.
        shell
            .ok()
            .flatten()
            .is_some_and(|shell| has_full_access(&shell))
    }

    /// For the blocking work of a task folder.
    fn commands(&self, runtime: &Handle) -> ProjectCommands {
        if runtime.block_on(self.given()) {
            ProjectCommands::Permitted
        } else {
            ProjectCommands::AgentBelowFullAccess
        }
    }

    /// Below full access Git starts none of the repository's hooks.
    async fn git(&self, git: &GitDriver) -> GitDriver {
        if self.given().await {
            git.clone()
        } else {
            git.with_hooks(HookPolicy::None)
        }
    }
}

struct Made {
    path: String,
    branch: String,
    /// The root of a task folder.
    folder: Option<String>,
    started_from_origin: bool,
    left_out: Option<String>,
}

struct Start {
    /// What the new branch starts from: a branch, or the commit fetched for it.
    from: String,
    /// The name of the ref it is measured against.
    base: String,
}

/// Everything one move works with.
struct Work {
    git: GitDriver,
    folders: Arc<TaskFolders>,
    permission: Permission,
    root: String,
    options: CreateWorktreeOptions,
}

impl Work {
    async fn create(
        &self,
        plan: Option<Plan>,
        input: &WorktreeMcpHandoffInput,
        start: Start,
        start_from_origin: bool,
        fetched: bool,
    ) -> Result<Made, String> {
        let Some(plan) = plan else {
            let request = CreateWorktreeInput {
                cwd: self.root.clone().into(),
                ref_name: start.from,
                new_ref_name: Some(input.branch.clone()),
                base_ref_name: Some(start.base),
                path: None,
            };
            let git = self.permission.git(&self.git).await;
            let made = git
                .create_worktree(&request, &self.options, &CancellationToken::new())
                .await
                .map_err(|error| error.to_string())?;
            return Ok(Made {
                path: made.worktree.path,
                branch: made.worktree.ref_name,
                folder: None,
                started_from_origin: fetched,
                left_out: None,
            });
        };
        let (folders, permission) = (Arc::clone(&self.folders), self.permission.clone());
        let (branch, base) = (input.branch.clone(), input.base_ref.clone());
        let runtime = Handle::current();
        let made = super::blocking(move || {
            folders.create(&Create {
                plan: &plan,
                branch: &branch,
                project_start: (&start.from, &start.base),
                base_branch: base.as_deref(),
                start_from_origin,
                commands: &|| permission.commands(&runtime),
                on_claimed: &|_, _| {},
                on_repository: &|_, _, _| {},
                cancel: &Cancel::default(),
            })
        });
        let made = made.await.map_err(|error| error.message)?;
        let made = made.map_err(|error| error.detail)?;
        Ok(Made {
            path: made.task_folder.project_path,
            branch: made.branch,
            folder: Some(made.task_folder.root),
            // The project's own command got the branch name, not the fetched commit.
            started_from_origin: !made.laid_out_by_project && (fetched || made.started_from_origin),
            left_out: left_out_detail(&made.skipped),
        })
    }

    /// Takes back a worktree no chat got.
    async fn remove(&self, made: &Made) {
        if let Some(folder) = made.folder.clone() {
            let (folders, permission) = (Arc::clone(&self.folders), self.permission.clone());
            let branch = made.branch.clone();
            let runtime = Handle::current();
            let removed = super::blocking(move || {
                folders.remove(
                    &folder,
                    &Remove {
                        force: true,
                        forget: true,
                        commands: &|| permission.commands(&runtime),
                        delete_branch: Some(&branch),
                        delete_branch_in: None,
                        inspect: None,
                    },
                )
            });
            if let Ok(Err(error)) = removed.await {
                tracing::warn!(%error, "a worktree no thread got stays");
            }
            return;
        }
        let git = self.permission.git(&self.git).await;
        if let Err(error) = remove_worktree(&git, &self.root, made).await {
            tracing::warn!(%error, "a worktree no thread got stays");
        }
    }
}

async fn remove_worktree(git: &GitDriver, root: &str, made: &Made) -> Result<(), DriverError> {
    let cancel = CancellationToken::new();
    let worktree = RemoveWorktreeInput {
        cwd: root.into(),
        path: made.path.clone(),
        force: true,
        allow_untracked: false,
    };
    git.remove_worktree(&worktree, &cancel).await?;
    let branch = DeleteBranchInput {
        cwd: root.into(),
        ref_name: made.branch.clone(),
        force: true,
    };
    git.delete_local_branch(&branch, &cancel).await.map(drop)
}

impl Call<'_> {
    pub(super) async fn list_worktrees(&self, input: ListInput) -> Answer {
        self.reads().await?;
        let target = self.target(input.thread_id.as_ref()).await?;
        let project = self.known_project(&target.project_id).await?;
        let (git, cancel) = (self.git(), CancellationToken::new());
        let mut request = ListRefsInput {
            cwd: project.workspace_root.clone().into(),
            query: input.query,
            cursor: input.cursor,
            include_matching_remote_refs: input.include_matching_remote_refs == Some(true),
            ref_kind: input.ref_kind,
            refresh: false,
            limit: input.limit,
        };
        // The folder of a removed worktree is gone, and one can hold no repository.
        if let Some(own) = target
            .worktree_path
            .filter(|own| *own != project.workspace_root && Path::new(own).is_dir())
        {
            let root = std::mem::replace(&mut request.cwd, own.into());
            match git.list_refs(&request, &cancel).await {
                Ok(listed) if listed.is_repo => return super::answer(listed),
                _ => request.cwd = root,
            }
        }
        let listed = git.list_refs(&request, &cancel).await;
        super::answer(listed.map_err(|error| Failure::internal(&error))?)
    }

    pub(super) fn starts_from_origin(&self, project: &ProjectId) -> Result<bool, ToolError> {
        let settings = self.mcp.settings.get();
        let settings = settings.map_err(|error| failed("Unable to read server settings", error))?;
        let own = settings.project_settings_overrides.get(project);
        Ok(own
            .and_then(|own| own.new_worktrees_start_from_origin)
            .unwrap_or(settings.new_worktrees_start_from_origin))
    }

    async fn worktree_project(&self, shell: &Shell) -> Result<ProjectRecord, ToolError> {
        let id = &shell.project_id;
        let project = self.find_project(id).await?;
        project.ok_or_else(|| {
            failure(
                Code::ProjectNotFound,
                format!("Project '{id}' was not found for thread '{}'.", shell.id),
            )
        })
    }

    pub(super) async fn worktree_status(&self) -> Answer {
        let shell = self.chat().await?;
        let project = self.worktree_project(&shell).await?;
        let mut branch = shell.branch;
        if let Some(worktree) = &shell.worktree_path {
            let git = self.git();
            let cancel = CancellationToken::new();
            let current = git.checked_out_branch(Path::new(worktree), &cancel).await;
            if let Ok(Some(current)) = current
                && branch.as_ref() != Some(&current)
            {
                self.mcp.host.checkout_changed(worktree);
                branch = Some(current);
            }
        }
        Ok(json!({
            "attached": shell.worktree_path.is_some(),
            "worktreePath": shell.worktree_path,
            "branch": branch,
            "projectWorkspaceRoot": project.workspace_root,
            "defaultStartFromOrigin": self.starts_from_origin(&shell.project_id)?,
        }))
    }

    pub(super) async fn move_to_worktree(&self, input: WorktreeMcpHandoffInput) -> Answer {
        let shell = self.live_chat().await?;
        let id = &shell.id;
        // A second worktree would belong to nobody.
        let Some(_moving) = self.mcp.handoffs.start(id) else {
            return Err(failure(
                Code::HandoffInProgress,
                format!("A worktree handoff is already in progress for thread '{id}'."),
            ));
        };
        if let Some(worktree) = &shell.worktree_path {
            return Err(attached(id, worktree));
        }
        let project = self.worktree_project(&shell).await?;
        let host = self.mcp.host.worktrees();
        let root = project.workspace_root.clone();
        let permission = Permission {
            threads: self.mcp.threads.clone(),
            thread: id.clone(),
        };
        let folders = host.task_folders();
        let (planner, of) = (Arc::clone(&folders), project.project_id.clone());
        let plan = super::blocking(move || planner.plan(&of, None, true, false)).await?;
        let plan = plan
            .map_err(|error| failed("Unable to read the project's repositories", error.detail))?;
        require_some_repository(plan.as_ref()).map_err(|error| invalid(error.detail))?;
        let is_repository = plan.as_ref().is_none_or(|plan| plan.project_is_repository);
        let git = host.git();
        let (base, start_from_origin) = self
            .worktree_base(&git, &project, &input, is_repository)
            .await?;
        let mut start = Start {
            from: base.clone(),
            base: base.clone(),
        };
        let mut fetched = false;
        if start_from_origin && is_repository {
            let found = permission
                .git(&git)
                .await
                .fetch_worktree_base_commit(
                    Path::new(&root),
                    &base,
                    None,
                    &CancellationToken::new(),
                )
                .await
                .map_err(|error| {
                    failed(
                        &format!("Unable to fetch the remote base of '{base}'"),
                        error,
                    )
                })?;
            if let Some(found) = found {
                start.from = found.commit_sha;
                start.base = format!("refs/remotes/{}", found.remote_ref_name);
                fetched = true;
            }
        }
        let work = Work {
            git,
            folders,
            permission,
            root,
            options: self.worktree_options(&project.project_id)?,
        };
        let made = work
            .create(plan, &input, start, start_from_origin, fetched)
            .await
            .map_err(|error| failed("Unable to create the worktree", error))?;
        let continuation = match self.bind(&made, &input, &shell).await {
            Ok(continuation) => continuation,
            Err(error) => {
                work.remove(&made).await;
                return Err(error);
            }
        };
        self.mcp.host.checkout_changed(&made.path);
        let full = work.permission.given().await;
        let setup = if input.run_setup_script == Some(false) || !full {
            json!({ "status": "skipped" })
        } else {
            self.run_setup(&work, &made, &shell).await
        };
        let mut note = if continuation["status"] == "scheduled" {
            "Handoff recorded. Changing the workspace ends this provider turn. The follow-up runs in the worktree and picks up the conversation. The worktree stays after the thread is deleted."
        } else {
            "Handoff recorded. The next message runs in the worktree. The worktree stays after the thread is deleted."
        }
        .to_owned();
        if input.run_setup_script != Some(false) && !full {
            note.push_str(
                " Project setup scripts do not run for a handoff from a thread below Full access.",
            );
        }
        if let Some(left_out) = &made.left_out {
            note.push(' ');
            note.push_str(left_out);
        }
        Ok(json!({
            "worktreePath": made.path,
            "branch": made.branch,
            "baseRef": base,
            "startedFromOrigin": made.started_from_origin,
            "setupScript": setup,
            "continuation": continuation,
            "note": note,
        }))
    }

    /// The branch the worktree starts from, and whether its newest remote state is fetched.
    async fn worktree_base(
        &self,
        git: &GitDriver,
        project: &ProjectRecord,
        input: &WorktreeMcpHandoffInput,
        is_repository: bool,
    ) -> Result<(String, bool), ToolError> {
        let cancel = CancellationToken::new();
        let root = &project.workspace_root;
        let start_from_origin = match input.start_from_origin {
            Some(start) => start,
            None => self.starts_from_origin(&project.project_id)?,
        };
        if !is_repository {
            // Each repository starts from its own default branch.
            let base = input.base_ref.clone().unwrap_or_else(|| "HEAD".to_owned());
            return Ok((base, start_from_origin));
        }
        let branch = &input.branch;
        let listed = git
            .list_refs(
                &ListRefsInput {
                    cwd: root.into(),
                    query: Some(branch.clone()),
                    ref_kind: Some(RefKind::Local),
                    ..ListRefsInput::default()
                },
                &cancel,
            )
            .await
            .map_err(|error| failed("Unable to read git status", error))?;
        if !listed.is_repo {
            return Err(invalid(format!(
                "Project workspace '{root}' is not a git repository."
            )));
        }
        let name = format!("refs/heads/{branch}");
        if self.commit(root, &name).await.is_some() {
            let checkout = listed
                .refs
                .into_iter()
                .find(|found| found.name == *branch && !found.is_remote)
                .and_then(|found| found.worktree_path);
            let (at, and) = checkout.map_or((String::new(), ""), |path| {
                (
                    format!(" and is checked out at '{path}'"),
                    " and its worktree",
                )
            });
            return Err(invalid(format!(
                "Branch '{branch}' already exists{at}. Choose a different branch name, or delete the existing branch{and} first."
            )));
        }
        let base = match &input.base_ref {
            Some(base) => Some(base.clone()),
            None => git
                .checked_out_branch(Path::new(root), &cancel)
                .await
                .map_err(|error| failed("Unable to read git status", error))?,
        };
        let base = base.ok_or_else(|| {
            invalid(
                "Could not determine the current branch of the project workspace (detached HEAD?). Pass baseRef explicitly.",
            )
        })?;
        Ok((base, start_from_origin))
    }

    fn worktree_options(&self, project: &ProjectId) -> Result<CreateWorktreeOptions, ToolError> {
        let settings = self.mcp.settings.get();
        let settings = settings.map_err(|error| failed("Unable to read server settings", error))?;
        let own = settings.project_settings_overrides.get(project);
        let submodules = own
            .and_then(|own| own.worktree_submodules)
            .or(settings.worktree_submodules);
        Ok(CreateWorktreeOptions {
            worktrees_directory: settings.worktrees_directory.clone(),
            submodules: submodules.map(|mode| match mode {
                WorktreeSubmodules::Recursive => SubmoduleMode::Recursive,
                WorktreeSubmodules::TopLevel => SubmoduleMode::TopLevel,
                WorktreeSubmodules::None => SubmoduleMode::None,
            }),
            ..CreateWorktreeOptions::default()
        })
    }

    /// Points the chat at the worktree and plans what goes on there, in one command: the change
    /// ends the turn that asked for it.
    async fn bind(&self, made: &Made, input: &WorktreeMcpHandoffInput, shell: &Shell) -> Answer {
        let id = &shell.id;
        // The user may have moved the chat while Git worked.
        let now = self.chat().await?;
        if let Some(worktree) = &now.worktree_path {
            return Err(attached(id, worktree));
        }
        if now.archived_at.is_some() {
            return Err(invalid(format!(
                "Thread '{id}' was archived while the worktree was being created; the handoff was rolled back."
            )));
        }
        let session = encoded(&self.mcp.tokens.namespace(&self.caller.asker));
        let one = uuid();
        let message_id = format!("message:mcp:{session}:worktree-continuation:{one}");
        let mut update = json!({
            "type": "thread.metadata.update",
            "commandId": format!("command:mcp:{session}:worktree-handoff:{one}"),
            "threadId": id,
            "branch": made.branch,
            "worktreePath": made.path,
            "expectedWorktreePath": null,
        });
        if let Some(text) = &input.continuation_prompt {
            update["continuation"] = json!({ "messageId": message_id, "text": text });
        } else if let Some(run) = &shell.active_run_id {
            update["continuation"] = json!({ "messageId": message_id, "resumeRunId": run });
        }
        let bound = self.mcp.threads.dispatch(command(update)?).await;
        let bound = bound.map_err(|error| {
            failed(
                "Unable to re-point the thread at the worktree",
                dispatch_failure(error).message,
            )
        })?;
        let run = bound
            .stored_events
            .iter()
            .find_map(|stored| match &stored.event {
                Event::RunCreated(event)
                    if event.payload.user_message_id.as_str() == message_id =>
                {
                    Some(event.payload.status)
                }
                _ => None,
            });
        Ok(match run {
            Some(RunStatus::Queued) => json!({ "status": "scheduled", "delivery": "queued" }),
            Some(_) => json!({ "status": "scheduled", "delivery": "started" }),
            None => json!({ "status": "skipped" }),
        })
    }

    async fn run_setup(&self, work: &Work, made: &Made, shell: &Shell) -> Value {
        let permission = work.permission.clone();
        let may_run: MayRun = Arc::new(move || {
            let permission = permission.clone();
            Box::pin(async move { permission.given().await })
        });
        let host = self.mcp.host.worktrees();
        let started = host
            .start_setup_script(SetupScriptRequest {
                thread_id: shell.id.clone(),
                project_id: shell.project_id.clone(),
                project_root: work.root.clone(),
                worktree_path: made.path.clone(),
                may_run,
                on_output_line: None,
            })
            .await;
        match started {
            Ok(Some(script)) => json!({
                "status": "started",
                "scriptName": script.name,
                "terminalId": script.terminal_id,
            }),
            Ok(None) => json!({ "status": "no-script" }),
            Err(detail) => {
                tracing::warn!(thread = %shell.id, detail, "a setup script did not start");
                json!({ "status": "failed", "detail": detail })
            }
        }
    }
}
