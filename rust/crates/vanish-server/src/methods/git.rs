//! `vcs.*`, `git.*` and `review.*`: the checkouts of the projects.

use std::path::Path;
use std::sync::Arc;

use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use vanish_contracts::{
    self as wire, ClientActivityReportInput, GitPreparePullRequestThreadInput,
    GitPreparePullRequestThreadResult, GitPreparePullRequestThreadResultPullRequest,
    GitPullRequestRefInput, GitResolvePullRequestResult, GitRunStackedActionInput, Never,
    ReviewBranchCommitsInput, ReviewDiffFileContentsInput, ReviewDiffPreviewInput,
    SourceControlProviderError, SourceControlProviderKind, ThreadEnvMode, VcsCreateRefInput,
    VcsCreateWorktreeInput2, VcsInitError, VcsInitInput, VcsListRefsInput, VcsPullInput,
    VcsRefreshStatusInput, VcsRemoveWorktreeInput, VcsStatusInput, VcsStatusSubscriptionInput,
    VcsSwitchRefInput, methods as m,
};
use vanish_core::model::SettingsSource as _;
use vanish_git::branches::{CreateRefInput, CreateRefResult, SwitchRefInput, SwitchRefResult};
use vanish_git::refs::ListRefsResult;
use vanish_git::review::{BranchCommitsResult, FileContents, PreviewResult};
use vanish_git::stacked::{StackedError, run_stacked_action};
use vanish_git::status::StatusError;
use vanish_git::sync::PullResult;
use vanish_git::worktree::CreateWorktreeInput;
use vanish_git::{DriverError, GitCommandError, VcsError, repo};
use vanish_github::checkout::CheckoutMode;
use vanish_github::pull::PullRequest;
use vanish_workspace::taskfolders::ProjectCommands;
use vanish_workspace::types::Cancel;

use crate::host::source::Stacked;
use crate::rpc::{Connection, End, Out, blocking, joined, same};
use crate::server::Server;

/// Why something about a checkout did not work, in the shape clients know.
#[derive(Debug, Serialize, thiserror::Error)]
#[serde(untagged)]
pub(super) enum Failure {
    #[error("{0}")]
    Git(Box<GitCommandError>),
    #[error("{0}")]
    Status(StatusError),
    #[error("{0}")]
    Manager(Box<wire::GitManagerError>),
    #[error("{0}")]
    Provider(Box<SourceControlProviderError>),
    #[error("Text generation failed in {}: {}", .0.operation, .0.detail)]
    Text(Box<wire::TextGenerationError>),
}

impl From<GitCommandError> for Failure {
    fn from(error: GitCommandError) -> Self {
        Self::Git(Box::new(error))
    }
}

impl From<StatusError> for Failure {
    fn from(error: StatusError) -> Self {
        Self::Status(error)
    }
}

fn command_error(operation: &str, cwd: &str, error: &DriverError) -> GitCommandError {
    error
        .command_error()
        .cloned()
        .unwrap_or_else(|| GitCommandError::new(operation, Path::new(cwd), error.to_string()))
}

fn manager_error(operation: &str, cwd: String, detail: String) -> Failure {
    Failure::Manager(Box::new(wire::GitManagerError {
        tag: Default::default(),
        operation: operation.to_owned(),
        cwd,
        reason: None,
        detail,
        cause: None,
    }))
}

fn stacked_error(cwd: &str, error: StackedError) -> Failure {
    const OPERATION: &str = "GitManager.runStackedAction";
    match error {
        StackedError::Manager {
            operation,
            cwd,
            detail,
        } => manager_error(operation, cwd, detail),
        StackedError::Driver(error) if error.command_error().is_some() => {
            command_error(OPERATION, cwd, &error).into()
        }
        StackedError::Host(error) => match error.downcast::<vanish_textgen::Error>() {
            Ok(error) => Failure::Text(Box::new(wire::TextGenerationError {
                tag: Default::default(),
                operation: error.operation.name().to_owned(),
                detail: error.detail,
                cause: None,
            })),
            Err(error) => manager_error(OPERATION, cwd.to_owned(), error.to_string()),
        },
        other => manager_error(OPERATION, cwd.to_owned(), other.to_string()),
    }
}

fn provider_error(
    operation: &str,
    cwd: &str,
    reference: &str,
    error: &vanish_github::Error,
) -> Failure {
    let Ok(provider) = SourceControlProviderKind::new("github") else {
        return manager_error(operation, cwd.to_owned(), error.to_string());
    };
    Failure::Provider(Box::new(SourceControlProviderError {
        tag: Default::default(),
        provider,
        operation: operation.to_owned(),
        cwd: cwd.to_owned(),
        command: None,
        repository: None,
        reference: Some(reference.to_owned()),
        reason: None,
        detail: error.to_string(),
        cause: None,
    }))
}

/// Git tidies up after a stop only when it is told through the token, so what was begun outlives
/// the request that wanted it until that is done.
async fn whole<T, F, Fut>(server: &Arc<Server>, work: F) -> T
where
    F: FnOnce(Arc<Server>, CancellationToken) -> Fut,
    Fut: Future<Output = T> + Send + 'static,
    T: Send + 'static,
{
    let cancel = server.stop.child_token();
    let guard = cancel.clone().drop_guard();
    let task = server.tasks.spawn(work(Arc::clone(server), cancel));
    let result = joined(task).await;
    drop(guard);
    result
}

/// Reads the status anew for whoever watches it, without keeping the request waiting.
fn refresh(server: &Arc<Server>, cwd: String) {
    let state = Arc::clone(server);
    server.spawn(async move {
        if let Err(error) = state.source.broadcaster.refresh_status(&cwd, false).await {
            tracing::warn!(%error, "could not refresh a Git status");
        }
    });
}

pub(super) async fn report_activity(
    connection: Arc<Connection>,
    input: ClientActivityReportInput,
) -> Result<(), Never> {
    let server = &connection.server;
    server.background.report(&connection.id, input);
    if server
        .background
        .somebody_looks(&server.records.settings.settings())
    {
        server.core.pulls.somebody_looks();
    }
    Ok(())
}

pub(super) async fn status(
    server: Arc<Server>,
    input: VcsStatusSubscriptionInput,
    mut out: Out<m::SubscribeVcsStatus>,
) -> Result<(), End<StatusError>> {
    let input = vanish_git::status::SubscriptionInput {
        cwd: input.cwd,
        include_remote: input.include_remote,
        omit_working_tree_files: input.omit_working_tree_files,
    };
    let mut events = server
        .source
        .broadcaster
        .stream_status(&input)
        .await
        .map_err(End::Failed)?;
    while let Some(event) = events.next().await {
        out.send(&event).await?;
    }
    Ok(())
}

pub(super) async fn branch(
    server: Arc<Server>,
    input: VcsStatusInput,
    mut out: Out<m::SubscribeVcsBranch>,
) -> Result<(), End<StatusError>> {
    let mut events = server
        .source
        .broadcaster
        .stream_branch_status(&input.cwd)
        .await
        .map_err(End::Failed)?;
    while let Some(event) = events.next().await {
        out.send(&event).await?;
    }
    Ok(())
}

pub(super) async fn refresh_branch(
    server: Arc<Server>,
    input: VcsStatusInput,
) -> Result<(), StatusError> {
    let source = &server.source;
    source.broadcaster.refresh_branch_status(&input.cwd).await?;
    Ok(())
}

pub(super) async fn refresh_status(
    server: Arc<Server>,
    input: VcsRefreshStatusInput,
) -> Result<Value, Failure> {
    let broadcaster = &server.source.broadcaster;
    let refreshed = broadcaster
        .refresh_status(&input.cwd, input.local_only == Some(true))
        .await?;
    if input.omit_result == Some(true) {
        return Ok(match refreshed.refs_digest {
            Some(digest) => json!({"omitted": true, "refsDigest": digest}),
            None => json!({"omitted": true}),
        });
    }
    serde_json::to_value(refreshed)
        .map_err(|error| manager_error("GitManager.refreshStatus", input.cwd, error.to_string()))
}

pub(super) async fn pull(
    server: Arc<Server>,
    input: VcsPullInput,
) -> Result<PullResult, GitCommandError> {
    let cwd = input.cwd.clone();
    let result = whole(&server, |server, cancel| async move {
        const OPERATION: &str = "GitWorkflowService.pullCurrentBranch";
        let driver = &server.disk.driver;
        let cwd = Path::new(&input.cwd);
        let failed = |error: &DriverError| command_error(OPERATION, &input.cwd, error);
        driver
            .require_repository(OPERATION, cwd, &cancel)
            .await
            .map_err(|error| failed(&error))?;
        let _lease = server.source.host.checkout_lease(&input.cwd).await;
        driver
            .pull_current_branch(cwd, &cancel)
            .await
            .map_err(|error| failed(&error))
    })
    .await?;
    refresh(&server, cwd);
    Ok(result)
}

pub(super) async fn list_refs(
    server: Arc<Server>,
    input: VcsListRefsInput,
) -> Result<ListRefsResult, GitCommandError> {
    const OPERATION: &str = "GitWorkflowService.listRefs";
    let cwd = input.cwd.clone();
    let input = same(&input)
        .map_err(|error| GitCommandError::new(OPERATION, Path::new(&cwd), error.to_string()))?;
    whole(&server, |server, cancel| async move {
        server
            .disk
            .driver
            .list_refs(&input, &cancel)
            .await
            .map_err(|error| command_error(OPERATION, &cwd, &error))
    })
    .await
}

fn task_folder_error(
    operation: &str,
    command: &str,
    cwd: String,
    detail: String,
) -> GitCommandError {
    GitCommandError {
        operation: operation.to_owned(),
        command: command.to_owned(),
        cwd,
        detail,
        ..GitCommandError::default()
    }
}

/// Everybody here is the owner of the machine, who may run what they approved.
fn permitted() -> ProjectCommands {
    ProjectCommands::Permitted
}

pub(super) async fn create_worktree(
    server: Arc<Server>,
    input: VcsCreateWorktreeInput2,
) -> Result<Value, GitCommandError> {
    let cwd = input.cwd.clone();
    let created = whole(&server, |server, cancel| async move {
        const OPERATION: &str = "GitWorkflowService.createWorktree";
        // A project that tracks repositories gets a task folder, as its new worktree threads do.
        let stopped = Cancel::default();
        let watching = tokio::spawn({
            let (cancel, stopped) = (cancel.clone(), stopped.clone());
            async move {
                cancel.cancelled().await;
                stopped.cancel();
            }
        });
        let folder = blocking({
            let server = Arc::clone(&server);
            let input = input.clone();
            move || {
                server.disk.task_folders.create_for_project_folder(
                    &input.cwd,
                    &input.ref_name,
                    input.new_ref_name.as_deref(),
                    input.base_ref_name.as_deref(),
                    &permitted,
                    &stopped,
                )
            }
        })
        .await;
        watching.abort();
        let folder = folder.map_err(|error| {
            let cwd = input.cwd.clone();
            task_folder_error("TaskFolders.create", "git worktree add", cwd, error.detail)
        })?;
        if let Some((path, ref_name)) = folder {
            return Ok(json!({"worktree": {"path": path, "refName": ref_name}}));
        }
        let driver = &server.disk.driver;
        let failed = |error: &DriverError| command_error(OPERATION, &input.cwd, error);
        driver
            .require_repository(OPERATION, Path::new(&input.cwd), &cancel)
            .await
            .map_err(|error| failed(&error))?;
        let request = CreateWorktreeInput {
            cwd: input.cwd.clone().into(),
            ref_name: input.ref_name.clone(),
            new_ref_name: input.new_ref_name.clone(),
            base_ref_name: input.base_ref_name.clone(),
            path: None,
        };
        let created = driver
            .create_worktree(
                &request,
                &server.records.worktree_options(&input.cwd).await,
                &cancel,
            )
            .await
            .map_err(|error| failed(&error))?
            .worktree;
        Ok(json!({"worktree": {"path": created.path, "refName": created.ref_name}}))
    })
    .await?;
    refresh(&server, cwd);
    Ok(created)
}

pub(super) async fn remove_worktree(
    server: Arc<Server>,
    input: VcsRemoveWorktreeInput,
) -> Result<(), GitCommandError> {
    let path = input.path.clone();
    blocking({
        let server = Arc::clone(&server);
        move || {
            server
                .disk
                .task_folders
                .remove_worktree(
                    &input.cwd,
                    &input.path,
                    input.force == Some(true),
                    &permitted,
                )
                .map_err(|error| {
                    task_folder_error(
                        "TaskFolders.remove",
                        "git worktree remove",
                        input.cwd.clone(),
                        error.detail,
                    )
                })
        }
    })
    .await?;
    // Whoever watches the removed checkout learns that it is no longer a repository. The client
    // refreshes the project's own folder itself.
    let state = Arc::clone(&server);
    server.spawn(async move {
        if let Err(error) = state.source.broadcaster.refresh_local_status(&path).await {
            tracing::debug!(%error, "could not refresh a removed checkout");
        }
    });
    Ok(())
}

pub(super) async fn create_ref(
    server: Arc<Server>,
    input: VcsCreateRefInput,
) -> Result<CreateRefResult, GitCommandError> {
    let cwd = input.cwd.clone();
    let switches = input.switch_ref == Some(true);
    let created = whole(&server, |server, cancel| async move {
        const OPERATION: &str = "GitWorkflowService.createRef";
        let driver = &server.disk.driver;
        let failed = |error: &DriverError| command_error(OPERATION, &input.cwd, error);
        driver
            .require_repository(OPERATION, Path::new(&input.cwd), &cancel)
            .await
            .map_err(|error| failed(&error))?;
        let _lease = if switches {
            let lease = server.source.host.checkout_lease(&input.cwd).await;
            server
                .source
                .host
                .assert_idle(OPERATION, &input.cwd)
                .await?;
            Some(lease)
        } else {
            None
        };
        let request = CreateRefInput {
            cwd: input.cwd.clone().into(),
            ref_name: input.ref_name.clone(),
            switch_ref: switches,
            start_point: None,
        };
        driver
            .create_ref(&request, &cancel)
            .await
            .map_err(|error| failed(&error))
    })
    .await?;
    if switches {
        server.source.broadcaster.refresh_after_checkout(&cwd).await;
    } else {
        refresh(&server, cwd);
    }
    Ok(created)
}

pub(super) async fn switch_ref(
    server: Arc<Server>,
    input: VcsSwitchRefInput,
) -> Result<SwitchRefResult, GitCommandError> {
    let cwd = input.cwd.clone();
    let switched = whole(&server, |server, cancel| async move {
        const OPERATION: &str = "GitWorkflowService.switchRef";
        let driver = &server.disk.driver;
        let failed = |error: &DriverError| command_error(OPERATION, &input.cwd, error);
        driver
            .require_repository(OPERATION, Path::new(&input.cwd), &cancel)
            .await
            .map_err(|error| failed(&error))?;
        let host = &server.source.host;
        let _lease = host.checkout_lease(&input.cwd).await;
        host.assert_idle(OPERATION, &input.cwd).await?;
        let request = SwitchRefInput {
            cwd: input.cwd.clone().into(),
            ref_name: input.ref_name.clone(),
        };
        driver
            .switch_ref(&request, &cancel)
            .await
            .map_err(|error| failed(&error))
    })
    .await?;
    server.source.broadcaster.refresh_after_checkout(&cwd).await;
    Ok(switched)
}

fn cause(error: &std::io::Error) -> Value {
    Value::String(error.to_string())
}

fn init_error(error: VcsError) -> VcsInitError {
    use vanish_contracts as c;
    let detail = error.to_string();
    match error {
        VcsError::Spawn { context, source } => {
            VcsInitError::VcsProcessSpawnError(c::VcsProcessSpawnError {
                tag: Default::default(),
                operation: context.operation.to_owned(),
                command: context.command,
                cwd: context.cwd,
                argument_count: Some(context.argument_count as u64),
                cause: cause(&source),
            })
        }
        VcsError::Exit {
            context,
            exit_code,
            detail,
            ..
        } => VcsInitError::VcsProcessExitError(c::VcsProcessExitError {
            tag: Default::default(),
            operation: context.operation.to_owned(),
            command: context.command,
            cwd: context.cwd,
            argument_count: Some(context.argument_count as u64),
            exit_code: exit_code.into(),
            detail,
            failure_kind: None,
            retryable: None,
            stderr_length: None,
            stderr_truncated: None,
        }),
        VcsError::RepositoryDetection {
            operation,
            cwd,
            detail,
        } => VcsInitError::VcsRepositoryDetectionError(c::VcsRepositoryDetectionError {
            tag: Default::default(),
            operation: operation.to_owned(),
            cwd,
            detail,
            cause: None,
        }),
        _ => VcsInitError::VcsUnsupportedOperationError(c::VcsUnsupportedOperationError {
            tag: Default::default(),
            operation: "VcsProvisioningService.initRepository".to_owned(),
            kind: c::VcsDriverKind::Git,
            detail,
        }),
    }
}

pub(super) async fn init(server: Arc<Server>, input: VcsInitInput) -> Result<(), VcsInitError> {
    if !matches!(
        input.kind,
        None | Some(wire::VcsDriverKind::Git | wire::VcsDriverKind::Unknown)
    ) {
        return Err(init_error(VcsError::Unsupported {
            operation: "VcsProvisioningService.initRepository",
            detail: "Only Git repositories can be created.".to_owned(),
        }));
    }
    let cwd = input.cwd.clone();
    whole(&server, |server, cancel| async move {
        let cwd = Path::new(&input.cwd);
        let result = repo::init_repository(&server.disk.git, cwd, &cancel).await;
        server.disk.driver.invalidate_refs(cwd).await;
        result.map_err(init_error)
    })
    .await?;
    refresh(&server, cwd);
    Ok(())
}

pub(super) async fn run_stacked(
    server: Arc<Server>,
    input: GitRunStackedActionInput,
    mut out: Out<m::GitRunStackedAction>,
) -> Result<(), End<Failure>> {
    let cwd = input.cwd.clone();
    let input = same(&input).map_err(|error| {
        let operation = "GitManager.runStackedAction";
        End::Failed(manager_error(operation, cwd.clone(), error.to_string()))
    })?;
    let (sender, mut events) = mpsc::unbounded_channel();
    let running = whole(&server, |server, cancel| async move {
        let source = &server.source;
        let _lease = source.host.action_lease(&cwd).await;
        let host = Stacked {
            host: &source.host,
            broadcaster: &source.broadcaster,
            texts: &server.texts,
            cwd: cwd.clone(),
        };
        let publish = move |event: &vanish_git::stacked::ActionEvent| {
            let _ = sender.send(event.clone());
        };
        let result =
            run_stacked_action(&source.commits, &host, &input, Some(&publish), &cancel).await;
        // A branch or a commit can land before a later step fails.
        source.host.changed(Path::new(&cwd)).await;
        refresh(&server, cwd.clone());
        result.map(drop).map_err(|error| stacked_error(&cwd, error))
    });
    tokio::pin!(running);
    let result = loop {
        tokio::select! {
            biased;
            Some(event) = events.recv() => out.send(&event).await?,
            result = &mut running => break result,
        }
    };
    while let Some(event) = events.recv().await {
        out.send(&event).await?;
    }
    result.map_err(End::Failed)
}

fn pull_request(pull: PullRequest) -> GitPreparePullRequestThreadResultPullRequest {
    use vanish_github::model::State;
    GitPreparePullRequestThreadResultPullRequest {
        number: pull.number,
        title: pull.title,
        url: pull.url,
        base_branch: pull.base_branch,
        head_branch: pull.head_branch,
        state: match pull.state {
            State::Open => wire::ChangeRequestState::Open,
            State::Closed => wire::ChangeRequestState::Closed,
            State::Merged => wire::ChangeRequestState::Merged,
        },
    }
}

pub(super) async fn resolve_pull_request(
    server: Arc<Server>,
    input: GitPullRequestRefInput,
) -> Result<GitResolvePullRequestResult, Failure> {
    let control = &server.source.control;
    let found = control
        .pull_request_named(Path::new(&input.cwd), &input.reference)
        .await
        .map_err(|error| {
            let operation = "getChangeRequest";
            provider_error(operation, &input.cwd, &input.reference, &error)
        })?;
    Ok(GitResolvePullRequestResult {
        pull_request: pull_request(found),
    })
}

pub(super) async fn prepare_pull_request(
    server: Arc<Server>,
    input: GitPreparePullRequestThreadInput,
) -> Result<GitPreparePullRequestThreadResult, Failure> {
    let cwd = input.cwd.clone();
    let prepared = whole(&server, |server, cancel| async move {
        const OPERATION: &str = "GitWorkflowService.preparePullRequestThread";
        let source = &server.source;
        let folder = Path::new(&input.cwd);
        server
            .disk
            .driver
            .require_repository(OPERATION, folder, &cancel)
            .await
            .map_err(|error| command_error(OPERATION, &input.cwd, &error))?;
        let (mode, _lease) = if input.mode == ThreadEnvMode::Local {
            let lease = source.host.checkout_lease(&input.cwd).await;
            source.host.assert_idle(OPERATION, &input.cwd).await?;
            (CheckoutMode::Local, Some(lease))
        } else {
            (CheckoutMode::Worktree, None)
        };
        source
            .control
            .prepare_pull_request_thread(
                folder,
                &input.reference,
                mode,
                &server.records.worktree_options(&input.cwd).await,
                &cancel,
            )
            .await
            .map_err(|error| {
                let operation = "preparePullRequestThread";
                provider_error(operation, &input.cwd, &input.reference, &error)
            })
    })
    .await?;
    refresh(&server, cwd);
    Ok(GitPreparePullRequestThreadResult {
        pull_request: pull_request(prepared.pull_request),
        branch: prepared.branch,
        worktree_path: prepared
            .worktree_path
            .map(|path| path.to_string_lossy().into_owned()),
        is_on_pull_request_head: prepared.is_on_pull_request_head,
    })
}

macro_rules! review {
    ($name:ident, $input:ty => $output:ty, $operation:literal, $work:ident) => {
        pub(super) async fn $name(
            server: Arc<Server>,
            input: $input,
        ) -> Result<$output, GitCommandError> {
            let cwd = input.cwd.clone();
            let input = same(&input).map_err(|error| {
                GitCommandError::new($operation, Path::new(&cwd), error.to_string())
            })?;
            whole(&server, |server, cancel| async move {
                let reviewer = &server.source.reviewer;
                reviewer
                    .$work(&input, &cancel)
                    .await
                    .map_err(|error| command_error($operation, &cwd, &error))
            })
            .await
        }
    };
}

review!(branch_commits, ReviewBranchCommitsInput => BranchCommitsResult, "ReviewService.getBranchCommits", branch_commits);
review!(diff_preview, ReviewDiffPreviewInput => PreviewResult, "ReviewService.getDiffPreview", preview);
review!(diff_file_contents, ReviewDiffFileContentsInput => FileContents, "ReviewService.getDiffFileContents", file_contents);
