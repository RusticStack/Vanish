//! The background part of a launch: the workspace, the setup script, then the run is released.
//! Cancelled cooperatively: between steps and in whatever takes long, never in the middle of a
//! command.

use std::collections::HashSet;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tokio::sync::broadcast::error::RecvError;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use vanish_contracts::{
    BranchNamingMode, ChatAttachment, CommandId, ModelSelection,
    OrchestrationV2ProviderFailureClass as FailureClass, OrchestrationV2RunStatus as RunStatus,
    OrchestrationV2ThreadLaunchWorkspaceStrategyWorktree as Worktree, OrchestrationV2TurnItem,
    OrchestrationV2TurnItemStatus as ItemStatus, OrchestrationV2TurnItemSystemNotice, ProjectId,
    ProviderInteractionMode, RunId, RuntimeMode, ThreadId, WorktreeSetupSnapshotSetupScript,
    WorktreeSetupStageId as Stage, WorktreeSetupStageStatus as Status, WorktreeSubmodules, lit,
};
use vanish_git::GitFailureReason;
use vanish_git::branch_name::{Naming, branch_name_from_title, generated_branch_name};
use vanish_git::branches::{DeleteBranchInput, RenameBranchInput};
use vanish_git::worktree::{
    CreateWorktreeInput, CreateWorktreeOptions, RemoveWorktreeInput, SubmoduleMode,
    SubmodulesDisabledBy, WorktreeProgress,
};
use vanish_github::clone::parse_progress_line;
use vanish_setup::{Begin, End, WorkspaceHold};
use vanish_workspace::taskfolders::{Create, Plan, ProjectCommands, Remove, left_out_detail};
use vanish_workspace::types::Cancel;

use super::check::{base_ref_missing, blocking, previous_checkout};
use super::{
    BranchNameRequest, Launches, Reservation, SetupExit, SetupScript, SetupScriptRequest,
    WorkspaceStrategy, branch,
};
use crate::ids;
use crate::model::{DomainEvent, Error, EventBody, EventMeta, IdRequest, ProjectRecord, Write};
use crate::sessions::bridge::{Failure, provider_failure};

/// Git redraws on every percent; clients get one update a second.
const PROGRESS_INTERVAL: Duration = Duration::from_secs(1);
const FIRST_RETRY: Duration = Duration::from_secs(1);
const LONGEST_RETRY: Duration = Duration::from_secs(30);

/// The first message, as far as preparing needs it.
pub(super) struct PreparedMessage {
    pub(super) text: String,
    pub(super) attachments: Vec<ChatAttachment>,
    /// Sent by a schedule: nobody is there to choose repositories.
    pub(super) scheduled: bool,
}

/// What one preparation works from.
pub(super) struct Preparation {
    /// The ids of the commands it dispatches start with this one.
    pub(super) command_id: CommandId,
    pub(super) project_id: ProjectId,
    pub(super) strategy: WorkspaceStrategy,
    /// The new thread's own model.
    pub(super) model_selection: ModelSelection,
    pub(super) message: Option<PreparedMessage>,
    pub(super) project_check_started_at: Option<String>,
    /// Set when a retry runs in the worktree an earlier attempt made from this base.
    pub(super) reused_base_ref: Option<String>,
    /// Set when an agent asked for this run, with the thread it asked from if it has one.
    pub(super) asked_by_agent: Option<Option<ThreadId>>,
}

enum Stopped {
    Cancelled,
    Failed(String),
}

impl Stopped {
    fn detail(&self) -> &str {
        match self {
            Self::Cancelled => "Worktree setup cancelled.",
            Self::Failed(detail) => detail,
        }
    }
}

impl From<Error> for Stopped {
    fn from(error: Error) -> Self {
        Self::Failed(error.receipt_message())
    }
}

fn check(stop: &CancellationToken) -> Result<(), Stopped> {
    if stop.is_cancelled() {
        Err(Stopped::Cancelled)
    } else {
        Ok(())
    }
}

/// A Git failure, or the cancel that caused it.
fn git_failed(stop: &CancellationToken, error: &vanish_git::DriverError) -> Stopped {
    if stop.is_cancelled() {
        Stopped::Cancelled
    } else {
        Stopped::Failed(error.detail())
    }
}

/// What has been made so far, so that a failure can take it back.
#[derive(Default)]
struct Made {
    worktree: Option<String>,
    branch: Option<String>,
    task_folder: Option<String>,
    /// Where the branch may be deleted with the task folder.
    repositories: Option<HashSet<String>>,
    /// What it went without: repositories, or files that `.worktreeinclude` names.
    left_out: Option<String>,
}

#[derive(Clone, Default)]
struct SharedMade(Arc<Mutex<Made>>);

impl SharedMade {
    fn lock(&self) -> MutexGuard<'_, Made> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A task that must not outlive the preparation that started it.
struct AbortOnDrop<T>(JoinHandle<T>);

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

struct Rename {
    command_id: CommandId,
    thread_id: ThreadId,
    run_id: Option<RunId>,
    old_branch: String,
    /// The worktree.
    cwd: String,
    /// The launch was given the worktree, which can be a task folder's.
    existing: bool,
    made: SharedMade,
}

fn progress(command_id: &CommandId, thread_id: &ThreadId, run_id: &RunId, phase: &str) -> Value {
    json!({
        "type": "prepared-run.progress",
        "commandId": format!("{command_id}:progress:{phase}"),
        "threadId": thread_id,
        "runId": run_id,
        "phase": phase,
    })
}

#[derive(Default)]
struct Attempt {
    made: SharedMade,
    terminal_id: Option<String>,
    /// The thread names the worktree, or never will.
    recorded: bool,
    released: bool,
    naming: Option<JoinHandle<Result<String, String>>>,
    renaming: Option<JoinHandle<()>>,
}

impl Launches {
    pub(super) fn schedule(
        &self,
        preparation: Preparation,
        thread_id: ThreadId,
        run_id: Option<RunId>,
        reservation: Reservation,
    ) {
        let holds = matches!(preparation.strategy, WorkspaceStrategy::Worktree(_))
            || preparation.reused_base_ref.is_some();
        // Held before the task starts, so that a message sent once the launch returns sees the
        // pending worktree.
        let hold = holds.then(|| self.setups.hold_workspace(&thread_id));
        let launches = self.clone();
        tokio::spawn(async move {
            launches
                .run_preparation(preparation, thread_id, run_id, hold)
                .await;
            drop(reservation);
        });
    }

    async fn run_preparation(
        &self,
        preparation: Preparation,
        thread_id: ThreadId,
        run_id: Option<RunId>,
        mut hold: Option<WorkspaceHold>,
    ) {
        let holds = hold.is_some();
        let stop = CancellationToken::new();
        let watcher = match &run_id {
            Some(run_id) if holds => {
                // Subscribed before the status is read, so that no stop is missed.
                let events = self.dispatcher.env.store.subscribe();
                if !self.still_preparing(&thread_id, run_id).await {
                    return;
                }
                let launches = self.clone();
                let (thread_id, run_id, stop) = (thread_id.clone(), run_id.clone(), stop.clone());
                Some(tokio::spawn(async move {
                    launches.watch_run(events, thread_id, run_id, stop).await;
                }))
            }
            _ => None,
        };
        let result = self
            .prepare(&preparation, &thread_id, run_id.as_ref(), &mut hold, &stop)
            .await;
        if let Some(watcher) = watcher {
            watcher.abort();
        }
        if let Err(error) = result {
            // No run carries this failure, so the next message must not start in the checkout.
            if run_id.is_none() && holds && matches!(error, Stopped::Failed(_)) {
                self.setups.fail_workspace(&thread_id, error.detail());
            }
            self.fail_run(
                &preparation.command_id,
                &thread_id,
                run_id.as_ref(),
                error.detail(),
                true,
            )
            .await;
        }
        drop(hold);
    }

    async fn still_preparing(&self, thread_id: &ThreadId, run_id: &RunId) -> bool {
        // A read that fails says nothing about the run.
        self.run(thread_id, run_id).await.map_or(true, |run| {
            run.is_some_and(|run| run.status == RunStatus::Preparing)
        })
    }

    /// Cancels the preparation when its run is stopped.
    async fn watch_run(
        &self,
        mut events: tokio::sync::broadcast::Receiver<Arc<crate::model::Publication>>,
        thread_id: ThreadId,
        run_id: RunId,
        stop: CancellationToken,
    ) {
        let ended = |status| matches!(status, RunStatus::Interrupted | RunStatus::Cancelled);
        loop {
            match events.recv().await {
                Ok(publication) => {
                    let stopped = publication.events.iter().any(|stored| {
                        matches!(&stored.event, DomainEvent::RunUpdated(event)
                            if event.payload.id == run_id && ended(event.payload.status))
                    });
                    if stopped {
                        break;
                    }
                }
                Err(RecvError::Lagged(_)) => {
                    if let Ok(Some(run)) = self.run(&thread_id, &run_id).await
                        && ended(run.status)
                    {
                        break;
                    }
                }
                Err(RecvError::Closed) => return,
            }
        }
        stop.cancel();
    }

    /// Ends a run whose workspace could not be prepared.
    pub(super) async fn fail_run(
        &self,
        command_id: &CommandId,
        thread_id: &ThreadId,
        run_id: Option<&RunId>,
        detail: &str,
        retry: bool,
    ) {
        let Some(run_id) = run_id else {
            tracing::warn!(thread = %thread_id, detail, "workspace preparation failed");
            return;
        };
        let failure = provider_failure(&Failure {
            class: Some(FailureClass::ValidationError),
            message: Some(detail),
            code: None,
            retryable: Some(false),
            reset_at: None,
        });
        let command = json!({
            "type": "prepared-run.fail",
            "commandId": format!("{command_id}:fail"),
            "threadId": thread_id,
            "runId": run_id,
            "failure": failure,
        });
        let mut delay = FIRST_RETRY;
        while let Err(error) = self.dispatch(command.clone()).await {
            tracing::warn!(thread = %thread_id, %error, detail, "preparation failure not stored");
            // A full disk refuses this too, and nothing else moves the run out of preparing, so
            // it would hold the queue until a restart. Goes on until the write works.
            if !retry || !self.still_preparing(thread_id, run_id).await {
                return;
            }
            tokio::time::sleep(delay).await;
            delay = (delay * 2).min(LONGEST_RETRY);
        }
    }

    async fn prepare(
        &self,
        preparation: &Preparation,
        thread_id: &ThreadId,
        run_id: Option<&RunId>,
        hold: &mut Option<WorkspaceHold>,
        stop: &CancellationToken,
    ) -> Result<(), Stopped> {
        let project = self
            .project(&preparation.project_id)
            .await?
            .ok_or_else(|| Stopped::Failed("Project no longer exists.".to_owned()))?;
        let begin = |base_ref: &str, branch: Option<&String>, stages| Begin {
            branch: branch.cloned(),
            base_ref: Some(base_ref.to_owned()),
            stages,
            project_check_started_at: preparation.project_check_started_at.clone(),
            stop: Some(stop.clone()),
        };
        let tracked = match (&preparation.strategy, &preparation.reused_base_ref) {
            (WorkspaceStrategy::Worktree(worktree), _) => {
                let input = begin(&worktree.base_ref, worktree.branch.as_ref(), Vec::new());
                self.setups.begin(thread_id, input);
                true
            }
            (strategy, Some(base_ref)) => {
                let branch = match strategy {
                    WorkspaceStrategy::ExistingWorktree(existing) => existing.branch.as_ref(),
                    _ => None,
                };
                let stages = vec![Stage::SetupScript, Stage::Agent];
                self.setups
                    .begin(thread_id, begin(base_ref, branch, stages));
                true
            }
            _ => false,
        };
        let mut attempt = Attempt::default();
        let result = self
            .steps(
                preparation,
                &project,
                thread_id,
                run_id,
                hold,
                stop,
                tracked,
                &mut attempt,
            )
            .await;
        match &result {
            Ok(()) => {
                if tracked {
                    self.setups.finish(thread_id, End::Done);
                }
            }
            Err(error) => {
                self.undo(preparation, &project, thread_id, tracked, attempt, error)
                    .await;
            }
        }
        result
    }

    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    async fn steps(
        &self,
        preparation: &Preparation,
        project: &ProjectRecord,
        thread_id: &ThreadId,
        run_id: Option<&RunId>,
        hold: &mut Option<WorkspaceHold>,
        stop: &CancellationToken,
        tracked: bool,
        attempt: &mut Attempt,
    ) -> Result<(), Stopped> {
        let command_id = &preparation.command_id;
        let reused = preparation.reused_base_ref.is_some();
        let message = preparation.message.as_ref();
        let worktree_strategy = match &preparation.strategy {
            WorkspaceStrategy::Worktree(worktree) => Some(worktree),
            _ => None,
        };
        let checkout = if worktree_strategy.is_some() && preparation.asked_by_agent.is_some() {
            tokio::select! {
                biased;
                () = stop.cancelled() => return Err(Stopped::Cancelled),
                slot = self.host.reserve_checkout() => slot,
            }
        } else {
            None
        };
        let generated = worktree_strategy.is_some_and(|worktree| worktree.branch.is_none());
        let mut branch = if generated {
            Some(self.temporary_branch(&preparation.project_id))
        } else {
            self.launch_branch(&preparation.strategy, &project.workspace_root)
                .await
        };
        let mut worktree_path = match &preparation.strategy {
            WorkspaceStrategy::ExistingWorktree(existing) => Some(existing.worktree_path.clone()),
            _ => None,
        };
        let renames = |branch: &Option<String>| {
            !reused
                && branch
                    .as_ref()
                    .is_some_and(|branch| generated || branch::is_temporary(branch))
        };
        // The agent waits for this name, so asking for it overlaps fetch, checkout and setup.
        if let Some(message) = message
            && (worktree_strategy.is_some() || worktree_path.is_some())
            && renames(&branch)
        {
            let launches = self.clone();
            let request = BranchNameRequest {
                project_id: preparation.project_id.clone(),
                cwd: worktree_path
                    .clone()
                    .unwrap_or_else(|| project.workspace_root.clone()),
                message: message.text.clone(),
                attachments: message.attachments.clone(),
                model_selection: preparation.model_selection.clone(),
            };
            let thread_id = thread_id.clone();
            attempt.naming = Some(tokio::spawn(async move {
                launches.branch_name(&thread_id, request).await
            }));
        }
        if let Some(worktree) = worktree_strategy {
            let wanted = branch.take().unwrap_or_else(branch::temporary);
            let (path, made_branch) = self
                .make_worktree(
                    preparation,
                    worktree,
                    project,
                    thread_id,
                    run_id,
                    wanted,
                    generated,
                    stop,
                    &attempt.made,
                )
                .await?;
            worktree_path = Some(path);
            branch = Some(made_branch);
        }
        drop(checkout);
        check(stop)?;
        // A reused worktree is not rewritten: that could undo the first attempt's rename.
        if !reused {
            // An existing worktree launched without a branch records its checkout's.
            let recorded = match (&branch, &worktree_path) {
                (Some(branch), _) => Some(branch.clone()),
                (None, Some(path)) => self.current_branch(path).await,
                (None, None) => None,
            };
            self.dispatch(json!({
                "type": "thread.metadata.update",
                "commandId": format!("{command_id}:workspace"),
                "threadId": thread_id,
                "branch": recorded,
                "worktreePath": worktree_path,
            }))
            .await?;
        }
        attempt.recorded = true;

        match (&worktree_path, &branch) {
            (Some(cwd), Some(old)) if message.is_some() && renames(&branch) => {
                let launches = self.clone();
                let job = Rename {
                    command_id: command_id.clone(),
                    thread_id: thread_id.clone(),
                    run_id: run_id.cloned(),
                    old_branch: old.clone(),
                    cwd: cwd.clone(),
                    existing: matches!(
                        preparation.strategy,
                        WorkspaceStrategy::ExistingWorktree(_)
                    ),
                    made: attempt.made.clone(),
                };
                let naming = attempt.naming.take();
                if let Some(naming) = naming {
                    attempt.renaming = Some(tokio::spawn(async move {
                        launches.rename(job, naming).await;
                    }));
                }
            }
            _ => {
                if let Some(naming) = attempt.naming.take() {
                    naming.abort();
                }
            }
        }

        if let (Some(run_id), Some(_)) = (run_id, &worktree_path) {
            self.dispatch(progress(command_id, thread_id, run_id, "setup"))
                .await?;
        }
        check(stop)?;
        let script_status = |status, detail: Option<&str>| {
            self.setups
                .status(thread_id, Stage::SetupScript, status, detail);
        };
        script_status(Status::Running, None);
        let commands = self.project_commands(preparation, thread_id).await;
        let script = match &worktree_path {
            Some(path) if commands == ProjectCommands::Permitted => self
                .host
                .start_setup_script(self.script_request(
                    preparation,
                    project,
                    thread_id,
                    path,
                    tracked,
                ))
                .await
                .map_err(Stopped::Failed)?,
            _ => None,
        };
        let mut alongside = None;
        match script {
            None => script_status(Status::Skipped, None),
            Some(SetupScript {
                name,
                command,
                terminal_id,
                cwd,
                runs_alongside_agent,
                completion,
            }) => {
                attempt.terminal_id = Some(terminal_id.clone());
                self.setups.update(thread_id, |snapshot| {
                    snapshot.setup_script = Some(WorktreeSetupSnapshotSetupScript {
                        name,
                        command,
                        terminal_id,
                    });
                });
                match completion {
                    None => script_status(Status::Done, None),
                    Some(completion) => {
                        let launches = self.clone();
                        let thread_id = thread_id.clone();
                        let ends = async move {
                            let exit = completion.await?;
                            launches
                                .script_ended(&thread_id, &cwd, exit, runs_alongside_agent)
                                .await
                        };
                        if runs_alongside_agent {
                            // Stored when the script ends, not after the agent starts.
                            alongside = Some(AbortOnDrop(tokio::spawn(ends)));
                        } else {
                            tokio::select! {
                                ended = ends => ended.map_err(Stopped::Failed)?,
                                () = stop.cancelled() => return Err(Stopped::Cancelled),
                            }
                        }
                    }
                }
            }
        }
        // The agent must start on the branch name the thread will show.
        if let Some(renaming) = attempt.renaming.take() {
            let _ = renaming.await;
        }
        check(stop)?;
        self.setups.mark_uncancellable(thread_id);
        let agent = |status| {
            self.setups.status(thread_id, Stage::Agent, status, None);
        };
        agent(Status::Running);
        if let Some(run_id) = run_id {
            self.dispatch(json!({
                "type": "prepared-run.release",
                "commandId": format!("{command_id}:release"),
                "threadId": thread_id,
                "runId": run_id,
            }))
            .await?;
        }
        attempt.released = true;
        *hold = None;
        agent(Status::Done);
        if let Some(mut ends) = alongside
            && let Ok(Err(detail)) = (&mut ends.0).await
        {
            script_status(Status::Failed, Some(&detail));
        }
        Ok(())
    }
}

/// Where worktrees go and whether they get their submodules.
struct WorktreeSettings {
    directory: String,
    submodules: Option<SubmoduleMode>,
}

fn submodule_mode(mode: &WorktreeSubmodules) -> SubmoduleMode {
    match mode {
        WorktreeSubmodules::Recursive => SubmoduleMode::Recursive,
        WorktreeSubmodules::TopLevel => SubmoduleMode::TopLevel,
        WorktreeSubmodules::None => SubmoduleMode::None,
    }
}

/// The path of `Submodule path 'x': checked out …`. Paths may contain quotes.
fn submodule_path(line: &str) -> Option<&str> {
    let rest = line.trim_start().strip_prefix("Submodule path '")?;
    rest.rfind("': ").map(|end| &rest[..end])
}

/// Turns what `git worktree add` reports into the setup's stages.
fn progress_sink(
    setups: vanish_setup::WorktreeSetups,
    thread_id: ThreadId,
    branch: String,
    made: SharedMade,
) -> Arc<dyn Fn(WorktreeProgress) + Send + Sync> {
    let reported: Mutex<Option<Instant>> = Mutex::new(None);
    Arc::new(move |progress| {
        let status = |stage, status, detail: Option<&str>| {
            setups.status(&thread_id, stage, status, detail);
        };
        match progress {
            WorktreeProgress::BranchCreated => {}
            WorktreeProgress::Claimed(path) => {
                let mut made = made.lock();
                made.worktree = Some(path.to_string_lossy().into_owned());
                // A task folder has already claimed the name its repositories share.
                made.branch.get_or_insert_with(|| branch.clone());
            }
            WorktreeProgress::Checkout { percent, .. } => {
                setups.progress(&thread_id, Stage::Checkout, Some(percent), None);
            }
            WorktreeProgress::IncludedFiles { done, total } => {
                let detail = format!("{done} of {total} ignored files copied");
                setups.progress(&thread_id, Stage::Checkout, None, Some(&detail));
            }
            WorktreeProgress::SubmodulesStarted => {
                status(Stage::Checkout, Status::Done, None);
                status(Stage::Submodules, Status::Running, None);
            }
            WorktreeProgress::SubmodulesDisabled(by) => {
                let source = match by {
                    SubmodulesDisabledBy::ProjectFile => "vanish.json",
                    SubmodulesDisabledBy::Settings => "settings",
                };
                let detail = format!("disabled in {source}");
                status(Stage::Submodules, Status::Skipped, Some(&detail));
            }
            WorktreeProgress::SubmoduleLine(line) => {
                if let Some(path) = submodule_path(&line) {
                    setups.progress(&thread_id, Stage::Submodules, None, Some(path));
                } else if parse_progress_line(&line).is_some() {
                    let mut reported = reported.lock().unwrap_or_else(PoisonError::into_inner);
                    if reported.is_none_or(|at| at.elapsed() >= PROGRESS_INTERVAL) {
                        *reported = Some(Instant::now());
                        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
                        setups.progress(&thread_id, Stage::Submodules, None, Some(&line));
                    }
                }
            }
            WorktreeProgress::SubmodulesFinished { ok: true, .. } => {
                status(Stage::Submodules, Status::Done, None);
            }
            WorktreeProgress::SubmodulesFinished { detail, .. } => {
                let detail = detail.as_deref().unwrap_or("submodule checkout failed");
                status(Stage::Submodules, Status::Warning, Some(detail));
            }
        }
    })
}

impl Launches {
    /// The user's naming mode and prefix for a project.
    fn naming(&self, project_id: &ProjectId) -> (BranchNamingMode, String) {
        let settings = self.dispatcher.env.settings.settings();
        let project = settings.project_settings_overrides.get(project_id);
        (
            project
                .and_then(|project| project.branch_naming_mode)
                .unwrap_or(settings.branch_naming_mode),
            project
                .and_then(|project| project.branch_name_prefix.clone())
                .unwrap_or_else(|| settings.branch_name_prefix.clone()),
        )
    }

    fn worktree_settings(&self, project_id: &ProjectId) -> WorktreeSettings {
        let settings = self.dispatcher.env.settings.settings();
        let submodules = settings
            .project_settings_overrides
            .get(project_id)
            .and_then(|project| project.worktree_submodules.as_ref())
            .or(settings.worktree_submodules.as_ref())
            .map(submodule_mode);
        WorktreeSettings {
            directory: settings.worktrees_directory.clone(),
            submodules,
        }
    }

    /// The name a new worktree starts on, in the shape of the user's naming mode.
    fn temporary_branch(&self, project_id: &ProjectId) -> String {
        let name = branch::temporary();
        let token = &name[name.len() - 8..];
        match self.naming(project_id) {
            (BranchNamingMode::Static, prefix) => {
                generated_branch_name(token, Naming::Static { prefix: &prefix })
            }
            (BranchNamingMode::Custom, _) => token.to_owned(),
            (BranchNamingMode::Semantic, _) => name,
        }
    }

    /// The agent waits for this name, so a title that somebody chose for the work gives it
    /// without a model. One that only repeats the start of the prompt was not chosen.
    async fn branch_name(
        &self,
        thread_id: &ThreadId,
        request: BranchNameRequest,
    ) -> Result<String, String> {
        if let (BranchNamingMode::Static, prefix) = self.naming(&request.project_id) {
            let thread = self
                .thread(thread_id)
                .await
                .map_err(|error| error.receipt_message())?
                .ok_or("Thread not found.")?;
            let chosen = thread.title_renamed == Some(true)
                || crate::decide::thread_state::is_subagent_lineage(&thread.lineage);
            let title = thread.title.strip_suffix("...").unwrap_or(&thread.title);
            let title = title.strip_suffix('.').unwrap_or(title);
            if chosen
                && !request.message.trim_start().starts_with(title)
                && let Some(name) = branch_name_from_title(&thread.title)
            {
                return Ok(generated_branch_name(
                    &name,
                    Naming::Static { prefix: &prefix },
                ));
            }
        }
        self.host.generate_branch_name(request).await
    }

    /// Whether the project's own code may run for this preparation. An agent has it run only
    /// from a thread in Full access: the one it asked from, or the one being prepared when it
    /// named none. Asked again before each piece of the project's code, since fetching and
    /// checking out in between can take minutes.
    async fn project_commands(
        &self,
        preparation: &Preparation,
        thread_id: &ThreadId,
    ) -> ProjectCommands {
        Asker::of(preparation, thread_id).permission(self).await
    }

    fn script_request(
        &self,
        preparation: &Preparation,
        project: &ProjectRecord,
        thread_id: &ThreadId,
        worktree_path: &str,
        follow: bool,
    ) -> SetupScriptRequest {
        let launches = self.clone();
        let asker = Asker::of(preparation, thread_id);
        let setups = self.setups.clone();
        let thread = thread_id.clone();
        SetupScriptRequest {
            thread_id: thread_id.clone(),
            project_id: preparation.project_id.clone(),
            project_root: project.workspace_root.clone(),
            worktree_path: worktree_path.to_owned(),
            may_run: Arc::new(move || {
                let (launches, asker) = (launches.clone(), asker.clone());
                Box::pin(
                    async move { asker.permission(&launches).await == ProjectCommands::Permitted },
                )
            }),
            on_output_line: follow.then(|| {
                Arc::new(move |line: &str| {
                    setups.output_line(&thread, Stage::SetupScript, line);
                }) as Arc<dyn Fn(&str) + Send + Sync>
            }),
        }
    }

    async fn script_ended(
        &self,
        thread_id: &ThreadId,
        cwd: &str,
        exit: SetupExit,
        runs_alongside_agent: bool,
    ) -> Result<(), String> {
        let status = |status, detail: Option<&str>| {
            self.setups
                .status(thread_id, Stage::SetupScript, status, detail);
        };
        if exit.skipped {
            status(Status::Skipped, None);
            return Ok(());
        }
        // A composer may have scanned the worktree before the script linked its skills.
        self.host.rescan_workspace(cwd).await;
        let code = exit
            .exit_code
            .map_or_else(|| "no exit code".to_owned(), |code| code.to_string());
        let detail = format!("exited with {code}");
        let done = exit.exit_code == Some(0);
        status(
            if done { Status::Done } else { Status::Failed },
            Some(&detail),
        );
        if done || runs_alongside_agent {
            Ok(())
        } else {
            Err(format!("Setup script exited with {code}."))
        }
    }

    /// Fetches the base and adds the worktree, or the task folder of a project with several
    /// repositories. Gives the worktree and its branch.
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    async fn make_worktree(
        &self,
        preparation: &Preparation,
        worktree: &Worktree,
        project: &ProjectRecord,
        thread_id: &ThreadId,
        run_id: Option<&RunId>,
        mut branch: String,
        generated: bool,
        stop: &CancellationToken,
        made: &SharedMade,
    ) -> Result<(String, String), Stopped> {
        let status = |stage, status, detail: Option<&str>| {
            self.setups.status(thread_id, stage, status, detail);
        };
        let root = Path::new(&project.workspace_root);
        let repositories = worktree
            .repositories
            .as_ref()
            .map(|items| items.iter().map(|item| item.path.clone()).collect());
        let plan = self
            .plan(
                &preparation.project_id,
                repositories,
                // Nobody is there to choose repositories for a scheduled run.
                preparation
                    .message
                    .as_ref()
                    .is_some_and(|message| message.scheduled),
                worktree.discovered_optional == Some(true),
            )
            .await
            .map_err(|error| Stopped::Failed(error.detail))?;
        // A plain project folder has no branch of its own to fetch or start from.
        let repository = plan.as_ref().is_none_or(|plan| plan.project_is_repository);
        if let Some(run_id) = run_id {
            self.dispatch(progress(
                &preparation.command_id,
                thread_id,
                run_id,
                "worktree",
            ))
            .await?;
        }
        let git = self.host.git();
        let base_ref = worktree.base_ref.as_str();
        let mut start_ref = base_ref.to_owned();
        let mut base_ref_name = base_ref.to_owned();
        let remote = if worktree.start_from_origin == Some(true) && repository {
            git.resolve_worktree_base_remote(root, base_ref, stop)
                .await
                .map_err(|error| git_failed(stop, &error))?
        } else {
            None
        };
        let fetch = if remote.is_some() {
            Status::Running
        } else {
            Status::Skipped
        };
        status(Stage::Fetch, fetch, None);
        let mut fetched = false;
        let remote_name = remote.as_ref().map(|remote| remote.remote_name.clone());
        if remote.is_some() {
            let found = git
                .fetch_worktree_base_commit(root, base_ref, remote, stop)
                .await
                .map_err(|error| git_failed(stop, &error))?;
            if let Some(found) = found {
                start_ref = found.commit_sha;
                base_ref_name = format!("refs/remotes/{}", found.remote_ref_name);
                fetched = true;
            }
            status(Stage::Fetch, Status::Done, None);
        }
        // `:/text` bases are commit searches, not refs.
        let resolves = !repository
            || fetched
            || start_ref.starts_with(':')
            || git
                .has_commit(root, previous_checkout(&start_ref), stop)
                .await
                .map_err(|error| git_failed(stop, &error))?;
        if !resolves {
            let name = match remote_name {
                Some(name) => Some(name),
                None => git.resolve_primary_remote_name(root, stop).await.ok(),
            };
            if let Some(base) = self.fallback_base(root, name, stop).await {
                start_ref = base.start_ref;
                base_ref_name = base.base_ref_name;
                self.setups.update(thread_id, |snapshot| {
                    snapshot.base_ref = Some(base_ref_name.clone());
                });
            }
        }
        check(stop)?;
        if repository && (generated || branch::is_temporary(&branch)) {
            let parts: Vec<&str> = branch.split('/').collect();
            for depth in 1..parts.len() {
                let parent = format!("refs/heads/{}", parts[..depth].join("/"));
                if git
                    .has_commit(root, &parent, stop)
                    .await
                    .map_err(|error| git_failed(stop, &error))?
                {
                    branch = if generated {
                        branch.replace('/', "-")
                    } else {
                        branch::flatten_temporary(&branch)
                    };
                    break;
                }
            }
        }
        status(Stage::Checkout, Status::Running, None);
        let (path, branch) = match plan {
            None => {
                let settings = self.worktree_settings(&preparation.project_id);
                let input = CreateWorktreeInput {
                    cwd: root.to_path_buf(),
                    ref_name: start_ref,
                    new_ref_name: Some(branch.clone()),
                    base_ref_name: Some(base_ref_name),
                    path: None,
                };
                let options = CreateWorktreeOptions {
                    worktrees_directory: settings.directory,
                    submodules: settings.submodules,
                    refresh_index_before_returning: false,
                    progress: Some(progress_sink(
                        self.setups.clone(),
                        thread_id.clone(),
                        branch,
                        made.clone(),
                    )),
                };
                let created =
                    git.create_worktree(&input, &options, stop)
                        .await
                        .map_err(|error| {
                            let missing = error.command_error().is_some_and(|error| {
                                error.reason == Some(GitFailureReason::RefNotFound)
                            });
                            if missing && !stop.is_cancelled() {
                                Stopped::Failed(base_ref_missing(project, base_ref))
                            } else {
                                git_failed(stop, &error)
                            }
                        })?;
                made.lock().left_out = created.not_copied;
                (created.worktree.path, created.worktree.ref_name)
            }
            Some(plan) => {
                self.make_task_folder(
                    preparation,
                    worktree,
                    plan,
                    thread_id,
                    branch,
                    (start_ref, base_ref_name),
                    stop,
                    made,
                )
                .await?
            }
        };
        let left_out = {
            let mut made = made.lock();
            made.worktree = Some(path.clone());
            made.branch = Some(branch.clone());
            made.left_out.clone()
        };
        self.setups.update(thread_id, |snapshot| {
            snapshot.worktree_path = Some(path.clone());
            snapshot.branch = Some(branch.clone());
            for stage in &mut snapshot.stages {
                if stage.id == Stage::Submodules && stage.status == Status::Pending {
                    stage.status = Status::Skipped;
                    stage.detail = Some("none".to_owned());
                }
            }
        });
        match &left_out {
            None => status(Stage::Checkout, Status::Done, None),
            Some(detail) => status(Stage::Checkout, Status::Warning, Some(detail)),
        }
        Ok((path, branch))
    }

    #[allow(clippy::too_many_arguments)]
    async fn make_task_folder(
        &self,
        preparation: &Preparation,
        worktree: &Worktree,
        plan: Plan,
        thread_id: &ThreadId,
        branch: String,
        (start_ref, base_ref_name): (String, String),
        stop: &CancellationToken,
        made: &SharedMade,
    ) -> Result<(String, String), Stopped> {
        let folders = self.host.task_folders();
        let cancel = Cancel::default();
        let job = {
            let (launches, asker) = (self.clone(), Asker::of(preparation, thread_id));
            let (cancel, made, setups) = (cancel.clone(), made.clone(), self.setups.clone());
            let thread_id = thread_id.clone();
            let base_branch = worktree.base_ref.clone();
            let start_from_origin = worktree.start_from_origin == Some(true);
            let runtime = tokio::runtime::Handle::current();
            move || {
                let may = || runtime.block_on(asker.permission(&launches));
                folders.create(&Create {
                    plan: &plan,
                    branch: &branch,
                    project_start: (&start_ref, &base_ref_name),
                    base_branch: Some(&base_branch),
                    start_from_origin,
                    commands: &may,
                    on_claimed: &|folder, claimed| {
                        let mut made = made.lock();
                        made.task_folder = Some(folder.root.clone());
                        made.worktree = Some(folder.project_path.clone());
                        made.branch = Some(claimed.to_owned());
                    },
                    on_repository: &|name, done, total| {
                        let detail = format!("{name} ({done} of {total})");
                        setups.progress(&thread_id, Stage::Checkout, None, Some(&detail));
                    },
                    cancel: &cancel,
                })
            }
        };
        let mut work = tokio::task::spawn_blocking(job);
        let joined = tokio::select! {
            joined = &mut work => joined,
            () = stop.cancelled() => {
                cancel.cancel();
                work.await
            }
        };
        let created = match joined {
            Ok(created) => created,
            Err(error) => return Err(Stopped::Failed(error.to_string())),
        };
        check(stop)?;
        let created = created.map_err(|error| Stopped::Failed(error.detail))?;
        // A repository added later can check out a branch the user already had.
        let repositories: HashSet<String> =
            std::iter::once(created.task_folder.project_root.clone())
                .chain(
                    created
                        .task_folder
                        .repositories
                        .iter()
                        .map(|entry| entry.repository_path.clone()),
                )
                .filter(|path| !created.existing_branch_in.contains(path))
                .collect();
        let mut made = made.lock();
        made.repositories = Some(repositories);
        made.left_out = left_out_detail(&created);
        Ok((created.task_folder.project_path, created.branch))
    }

    /// Gives the branch of a new worktree its generated name, and the threads that share it.
    async fn rename(&self, job: Rename, naming: JoinHandle<Result<String, String>>) {
        let renamed = match naming.await {
            Ok(Ok(name)) => self.rename_to(&job, name).await,
            Ok(Err(error)) => Err(error),
            Err(error) => Err(error.to_string()),
        };
        let Err(error) = renamed else {
            return;
        };
        tracing::warn!(thread = %job.thread_id, branch = job.old_branch, error, "worktree branch not renamed");
        if let Some(run_id) = &job.run_id
            && let Err(failed) = self
                .branch_notice(&job.thread_id, run_id, &job.old_branch, &error)
                .await
        {
            tracing::warn!(thread = %job.thread_id, %failed, "branch rename failure not recorded");
        }
    }

    async fn rename_to(&self, job: &Rename, name: String) -> Result<(), String> {
        let told = |error: Error| error.receipt_message();
        let created_folder = job.made.lock().task_folder.clone();
        let folders = self.host.task_folders();
        // A reused task folder renames as a whole only when the thread owns all of it.
        let existing = if created_folder.is_none() && job.existing {
            let (folders, cwd) = (Arc::clone(&folders), job.cwd.clone());
            let found = blocking(move || folders.find(&cwd))
                .await
                .map_err(|error| error.detail)?;
            found.filter(|folder| {
                crate::dispatch::restore::resolve(&folder.project_path)
                    == crate::dispatch::restore::resolve(&job.cwd)
            })
        } else {
            None
        };
        let task_folder = created_folder.or_else(|| existing.as_ref().map(|f| f.root.clone()));
        let renamed = match task_folder {
            None => {
                let input = RenameBranchInput {
                    cwd: job.cwd.clone().into(),
                    old_branch: job.old_branch.clone(),
                    new_branch: name,
                    exact_name: false,
                };
                self.host
                    .git()
                    .rename_branch(&input, &CancellationToken::new())
                    .await
                    .map_err(|error| error.detail())?
                    .branch
            }
            Some(root) => {
                let old = job.old_branch.clone();
                blocking(move || folders.rename_branch(&root, &old, &name))
                    .await
                    .map_err(|error| error.detail)?
            }
        };
        job.made.lock().branch = Some(renamed.clone());
        let mut shared = vec![job.cwd.clone()];
        shared.extend(
            existing
                .iter()
                .flat_map(|folder| &folder.repositories)
                .map(|repository| repository.worktree_path.clone())
                .filter(|checkout| *checkout != job.cwd),
        );
        let update = |thread_id: &ThreadId, command_id: String, path: Option<&str>| {
            let mut command = json!({
                "type": "thread.metadata.update",
                "commandId": command_id,
                "threadId": thread_id,
                "branch": renamed,
                "expectedBranch": job.old_branch,
                "expectedWorktreePath": path,
            });
            if *thread_id == job.thread_id {
                command["worktreePath"] = json!(job.cwd);
            }
            command
        };
        let command_id = format!("{}:branch-rename", job.command_id);
        if let Err(error) = self
            .dispatch(update(&job.thread_id, command_id.clone(), Some(&job.cwd)))
            .await
        {
            tracing::warn!(thread = %job.thread_id, %error, "thread branch not updated");
        }
        // Parents first, so that children inherit names; each pass reads the ones made since.
        let mut visited = HashSet::from([job.thread_id.clone()]);
        loop {
            let sharing = self
                .threads_on_branch(&shared, &job.old_branch)
                .await
                .map_err(told)?;
            let mut found = false;
            for (thread_id, path) in sharing {
                if !visited.insert(thread_id.clone()) {
                    continue;
                }
                found = true;
                let command = update(&thread_id, format!("{command_id}:{thread_id}"), Some(&path));
                if let Err(error) = self.dispatch(command).await {
                    tracing::warn!(thread = %thread_id, %error, "shared thread branch not updated");
                }
            }
            if !found {
                return Ok(());
            }
        }
    }

    /// The threads, archived ones too, whose worktree is one of `paths` and still names `branch`.
    async fn threads_on_branch(
        &self,
        paths: &[String],
        branch: &str,
    ) -> Result<Vec<(ThreadId, String)>, Error> {
        let (paths, branch) = (paths.to_vec(), branch.to_owned());
        self.dispatcher
            .env
            .store
            .read(move |conn| {
                let mut statement = conn.prepare_cached(
                    "SELECT id FROM threads WHERE worktree = ?1 AND deleted_at IS NULL
                       AND json_extract(body, '$.branch') = ?2",
                )?;
                let mut found = Vec::new();
                for path in paths {
                    let ids = statement
                        .query_map([path.as_str(), branch.as_str()], |row| {
                            row.get::<_, String>(0)
                        })?
                        .collect::<Result<Vec<_>, _>>()?;
                    found.extend(
                        ids.into_iter()
                            .filter_map(|id| ThreadId::new(id).ok())
                            .map(|id| (id, path.clone())),
                    );
                }
                Ok(found)
            })
            .await
    }

    async fn branch_notice(
        &self,
        thread_id: &ThreadId,
        run_id: &RunId,
        branch: &str,
        error: &str,
    ) -> Result<(), Error> {
        let env = self.dispatcher.env.clone();
        let (thread_id, run_id) = (thread_id.clone(), run_id.clone());
        let message =
            format!("Could not rename the worktree branch, so it stays {branch}. {error}");
        self.dispatcher
            .env
            .store
            .transact(move |tx| {
                let now = env.clock.now();
                let id = vanish_contracts::EventId::new(env.ids.allocate(IdRequest::Event))
                    .map_err(|error| Error::StoredRecord {
                        table: "event",
                        cause: error.to_string(),
                    })?;
                let meta = EventMeta::new(id, thread_id.clone(), now).run(&run_id);
                let notice = OrchestrationV2TurnItem::SystemNotice(Box::new(
                    OrchestrationV2TurnItemSystemNotice {
                        tool_non_execution_kind: None,
                        tool_surface: None,
                        tool_icon: None,
                        tool_source: None,
                        id: ids::run_signal_turn_item(&run_id, "branch-rename"),
                        thread_id: thread_id.clone(),
                        run_id: Some(run_id.clone()),
                        node_id: None,
                        provider_thread_id: None,
                        provider_turn_id: None,
                        native_item_ref: None,
                        parent_item_id: None,
                        // The store gives it the next place in the thread.
                        ordinal: 0,
                        status: ItemStatus::Completed,
                        title: Some("Branch not renamed".to_owned()),
                        started_at: Some(now),
                        completed_at: Some(now),
                        updated_at: now,
                        r#type: lit::SystemNotice,
                        message,
                        level: None,
                        mcp_sign_in: None,
                    },
                ));
                tx.write(Write {
                    events: vec![meta.event(EventBody::TurnItemUpdated(Box::new(notice)))],
                    ..Write::default()
                })?;
                Ok(())
            })
            .await
    }

    /// Takes back what a failed or cancelled attempt made.
    async fn undo(
        &self,
        preparation: &Preparation,
        project: &ProjectRecord,
        thread_id: &ThreadId,
        tracked: bool,
        mut attempt: Attempt,
        error: &Stopped,
    ) {
        if let Some(naming) = attempt.naming.take() {
            naming.abort();
        }
        // A rename under way finishes, with the thread updates it makes.
        if let Some(renaming) = attempt.renaming.take() {
            let _ = renaming.await;
        }
        let cancelled = matches!(error, Stopped::Cancelled);
        if tracked {
            let end = match error {
                Stopped::Cancelled => End::Cancelled,
                Stopped::Failed(detail) => End::Failed(Some(detail)),
            };
            self.setups.finish(thread_id, end);
        }
        if cancelled && let Some(terminal_id) = &attempt.terminal_id {
            self.host.close_terminal(thread_id, terminal_id).await;
        }
        let worktree = attempt.made.lock().worktree.clone();
        let abandoned = (cancelled && !attempt.released) || !attempt.recorded;
        if tracked
            && abandoned
            && let Some(path) = worktree
            && let Err(cause) = self
                .remove_abandoned(preparation, project, thread_id, path.clone(), &attempt)
                .await
        {
            tracing::warn!(thread = %thread_id, path, cause, "abandoned worktree not removed");
        }
    }

    async fn remove_abandoned(
        &self,
        preparation: &Preparation,
        project: &ProjectRecord,
        thread_id: &ThreadId,
        path: String,
        attempt: &Attempt,
    ) -> Result<(), String> {
        let (branch, task_folder, repositories) = {
            let made = attempt.made.lock();
            (
                made.branch.clone(),
                made.task_folder.clone(),
                made.repositories.clone(),
            )
        };
        // A launch can bind a repository inside a task folder during setup.
        let root = task_folder.as_deref().unwrap_or(&path);
        if self
            .worktree_is_shared(root, thread_id)
            .await
            .map_err(|error| error.receipt_message())?
        {
            return Ok(());
        }
        // The binding stays when removal fails, so that a retry can find the checkout.
        match task_folder {
            None => {
                let git = self.host.git();
                let never = CancellationToken::new();
                let cwd = Path::new(&project.workspace_root);
                let input = RemoveWorktreeInput {
                    cwd: cwd.to_path_buf(),
                    path: path.clone(),
                    force: true,
                    allow_untracked: false,
                };
                git.remove_worktree(&input, &never)
                    .await
                    .map_err(|error| error.detail())?;
                if let Some(branch) = branch {
                    let input = DeleteBranchInput {
                        cwd: cwd.to_path_buf(),
                        ref_name: branch,
                        force: true,
                    };
                    if let Err(error) = git.delete_local_branch(&input, &never).await {
                        tracing::warn!(%error, "abandoned branch not deleted");
                    }
                }
            }
            Some(root) => {
                let folders = self.host.task_folders();
                let (launches, asker) = (self.clone(), Asker::of(preparation, thread_id));
                let runtime = tokio::runtime::Handle::current();
                let removal = blocking(move || {
                    let may = || runtime.block_on(asker.permission(&launches));
                    folders.remove(
                        &root,
                        &Remove {
                            force: true,
                            forget: true,
                            commands: &may,
                            delete_branch: branch.as_deref(),
                            delete_branch_in: repositories.as_ref(),
                            inspect: None,
                        },
                    )
                })
                .await
                .map_err(|error| error.detail)?;
                if !removal.kept.is_empty() {
                    let kept: Vec<&str> =
                        removal.kept.iter().map(|(path, _)| path.as_str()).collect();
                    return Err(format!("Kept {}.", kept.join(", ")));
                }
            }
        }
        let cleared = self
            .dispatch(json!({
                "type": "thread.metadata.update",
                "commandId": format!("{}:cancel-workspace", preparation.command_id),
                "threadId": thread_id,
                "expectedWorktreePath": attempt.recorded.then_some(path),
                "worktreePath": null,
                "branch": null,
            }))
            .await;
        if let Err(error) = cleared {
            tracing::warn!(thread = %thread_id, %error, "removed worktree still named");
        }
        Ok(())
    }

    /// Another thread works in the folder or inside it.
    async fn worktree_is_shared(&self, root: &str, owner: &ThreadId) -> Result<bool, Error> {
        let owner = owner.clone();
        let others = self
            .dispatcher
            .env
            .store
            .read(move |conn| {
                let mut statement = conn.prepare_cached(
                    "SELECT worktree FROM threads
                     WHERE worktree IS NOT NULL AND deleted_at IS NULL AND id <> ?1",
                )?;
                let paths = statement
                    .query_map([owner.as_str()], |row| row.get::<_, String>(0))?
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(paths)
            })
            .await?;
        let root = root.to_owned();
        Ok(blocking(move || {
            let root = crate::dispatch::restore::resolve(&root);
            others
                .iter()
                .any(|other| crate::dispatch::restore::resolve(other).starts_with(&root))
        })
        .await)
    }
}

/// Who asked for a preparation, as far as running the project's code goes.
#[derive(Clone)]
struct Asker {
    /// The thread an agent asked from.
    agent: Option<ThreadId>,
}

impl Asker {
    fn of(preparation: &Preparation, thread_id: &ThreadId) -> Self {
        Self {
            agent: preparation
                .asked_by_agent
                .as_ref()
                .map(|asked_from| asked_from.clone().unwrap_or_else(|| thread_id.clone())),
        }
    }

    async fn permission(&self, launches: &Launches) -> ProjectCommands {
        let Some(agent) = &self.agent else {
            return ProjectCommands::Permitted;
        };
        // A thread that cannot be read might be below Full access.
        let full = matches!(
            launches.thread(agent).await,
            Ok(Some(thread)) if thread.deleted_at.is_none()
                && thread.runtime_mode == RuntimeMode::FullAccess
                && thread.interaction_mode == ProviderInteractionMode::Default
        );
        if full {
            ProjectCommands::Permitted
        } else {
            ProjectCommands::AgentBelowFullAccess
        }
    }
}

#[cfg(test)]
mod tests {
    use super::submodule_path;

    #[test]
    fn a_submodule_path_keeps_its_quotes() {
        assert_eq!(
            submodule_path("  Submodule path 'a/it's': checked out 'abc'"),
            Some("a/it's")
        );
        assert_eq!(submodule_path("Cloning into 'a'..."), None);
    }
}
