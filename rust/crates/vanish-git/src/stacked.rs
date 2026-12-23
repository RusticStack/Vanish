//! The commit and push steps of a stacked action, with the progress a client shows.
//!
//! What this crate does not own (status, refs, text generation, pull requests) comes from a
//! [`StackedHost`].

use std::future::Future;
use std::path::Path;
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::Duration;

use regex::Regex;
use serde::{Deserialize, Deserializer, Serialize};
use tokio_util::sync::CancellationToken;

use crate::branch_name::{feature_branch_name, unused_feature_branch_name};
use crate::commit::{CommitOptions, CommitStage, PatchDetail};
use crate::error::OutputStream;
use crate::exec::{Call, CommandProgress, CommitDriver, DriverError};
use crate::push::{PushOptions, PushState, PushStatus};
use crate::text::{grapheme_prefix, js_trim, js_trim_end, utf16_floor, utf16_len};

const COMMIT_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const SUMMARY_LIMIT: usize = 8_000;
const PATCH_LIMIT: usize = 50_000;
const PROGRESS_TEXT_LIMIT: usize = 500;
const SUBJECT_LIMIT: usize = 72;
const TOAST_DESCRIPTION_LIMIT: usize = 72;
const COMMIT_MESSAGE_LIMIT: usize = 10_000;
const INDEX_SYNC_FAILED: &str =
    "Git could not update its index after the commit. Check git status before your next commit.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StackedAction {
    Commit,
    Push,
    CreatePr,
    CommitPush,
    CommitPushPr,
}

impl StackedAction {
    fn commits(self) -> bool {
        matches!(self, Self::Commit | Self::CommitPush | Self::CommitPushPr)
    }

    fn opens_pull_request(self) -> bool {
        matches!(self, Self::CreatePr | Self::CommitPushPr)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Branch,
    Commit,
    Push,
    Pr,
}

/// What a client asks for.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StackedInput {
    #[serde(deserialize_with = "trimmed")]
    pub action_id: String,
    pub cwd: String,
    pub action: StackedAction,
    #[serde(default, deserialize_with = "commit_message")]
    pub commit_message: Option<String>,
    #[serde(default)]
    pub feature_branch: bool,
    /// The branch the user confirmed; the action fails if the checkout has moved off it.
    #[serde(default)]
    pub expected_branch: Option<String>,
    #[serde(default, deserialize_with = "file_paths")]
    pub file_paths: Option<Vec<String>>,
    #[serde(default)]
    pub thread_id: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
}

fn trimmed<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    let text = String::deserialize(deserializer)?;
    let text = js_trim(&text);
    if text.is_empty() {
        return Err(serde::de::Error::custom("expected a non-empty string"));
    }
    Ok(text.to_owned())
}

fn commit_message<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    let message = trimmed(deserializer)?;
    if utf16_len(&message) > COMMIT_MESSAGE_LIMIT {
        return Err(serde::de::Error::custom("commit message is too long"));
    }
    Ok(Some(message))
}

fn file_paths<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Vec<String>>, D::Error> {
    let paths = Vec::<String>::deserialize(deserializer)?;
    if paths.is_empty() || paths.iter().any(|path| js_trim(path).is_empty()) {
        return Err(serde::de::Error::custom("expected non-empty file paths"));
    }
    Ok(Some(paths))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BranchStatus {
    Created,
    SkippedNotRequested,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BranchStep {
    pub status: BranchStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CommitStatus {
    Created,
    SkippedNoChanges,
    SkippedNotRequested,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitStep {
    pub status: CommitStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit_sha: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PushStepStatus {
    Pushed,
    SkippedNotRequested,
    SkippedUpToDate,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PushStep {
    pub status: PushStepStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upstream_branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub set_upstream: Option<bool>,
    /// For the pull request step; not on the wire.
    #[serde(skip)]
    pub push_remote: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PrStatus {
    Created,
    OpenedExisting,
    #[default]
    SkippedNotRequested,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrStep {
    pub status: PrStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub number: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head_branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// What the completion toast offers next.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ToastCta {
    None,
    OpenPr { label: String, url: String },
    RunAction { label: String, action: ToastAction },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ToastAction {
    pub kind: StackedAction,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Toast {
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub cta: ToastCta,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StackedResult {
    pub action: StackedAction,
    pub branch: BranchStep,
    pub commit: CommitStep,
    pub push: PushStep,
    pub pr: PrStep,
    pub toast: Toast,
}

/// One progress event of an action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionEvent {
    pub action_id: String,
    pub cwd: String,
    pub action: StackedAction,
    #[serde(flatten)]
    pub event: Event,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum Event {
    ActionStarted {
        phases: Vec<Phase>,
    },
    PhaseStarted {
        phase: Phase,
        label: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        created_branch: Option<String>,
    },
    HookStarted {
        hook_name: String,
    },
    HookOutput {
        hook_name: Option<String>,
        stream: &'static str,
        text: String,
    },
    HookFinished {
        hook_name: String,
        exit_code: Option<i64>,
        duration_ms: Option<u64>,
    },
    ActionFinished {
        result: Box<StackedResult>,
    },
    ActionFailed {
        phase: Option<Phase>,
        message: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        created_branch: Option<String>,
    },
}

/// Receives events on the task that runs the action; it must not block.
pub type ActionSink<'p> = dyn Fn(&ActionEvent) + Send + Sync + 'p;

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum StackedError {
    #[error("Git manager failed in {operation}: {detail}")]
    Manager {
        operation: &'static str,
        cwd: String,
        detail: String,
    },
    #[error(transparent)]
    Driver(#[from] DriverError),
    /// A failure of the host, with its own message.
    #[error(transparent)]
    Host(Box<dyn std::error::Error + Send + Sync>),
}

/// The checkout as local status reads it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CheckoutStatus {
    /// `None` on a detached HEAD.
    pub branch: Option<String>,
    pub has_upstream: bool,
    pub ahead_count: u64,
}

/// The checkout after the last step, for the completion toast.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FinalCheckout {
    pub is_default_branch: bool,
    pub has_upstream: bool,
}

/// What a commit message is written from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitMessageRequest<'a> {
    pub cwd: &'a Path,
    pub branch: Option<&'a str>,
    pub staged_summary: String,
    pub staged_patch: String,
    pub include_branch: bool,
    pub thread_id: Option<&'a str>,
    pub project_id: Option<&'a str>,
}

/// What text generation wrote.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GeneratedCommitMessage {
    pub subject: String,
    pub body: String,
    pub branch: Option<String>,
    /// Whether the writing style asks for Conventional Commits.
    pub conventional_commits: bool,
}

/// What the pull request step is told about the steps before it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullRequestRequest<'a> {
    pub cwd: &'a Path,
    /// The branch that was pushed; the request must not follow a later checkout.
    pub branch: Option<&'a str>,
    pub push: &'a PushStep,
    pub thread_id: Option<&'a str>,
    pub project_id: Option<&'a str>,
}

/// The parts of a stacked action that live outside this crate.
pub trait StackedHost: Send + Sync {
    /// Local status, without line counts.
    fn status(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> impl Future<Output = Result<CheckoutStatus, StackedError>> + Send;

    /// Remote status right before a push, after refreshing the upstream.
    fn push_state(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> impl Future<Output = Result<PushState, StackedError>> + Send;

    fn generate_commit_message(
        &self,
        request: CommitMessageRequest<'_>,
        cancel: &CancellationToken,
    ) -> impl Future<Output = Result<GeneratedCommitMessage, StackedError>> + Send;

    fn local_branch_names(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> impl Future<Output = Result<Vec<String>, StackedError>> + Send;

    /// Creates `branch` at `start_point` and checks it out.
    fn create_and_switch(
        &self,
        cwd: &Path,
        branch: &str,
        start_point: &str,
        cancel: &CancellationToken,
    ) -> impl Future<Output = Result<(), StackedError>> + Send;

    /// Keeps other writers off the working tree until the guard drops, after the commit.
    fn lease_local_changes(&self, _cwd: &Path) -> impl Future<Output = Box<dyn Send>> + Send {
        async { Box::new(()) as Box<dyn Send> }
    }

    /// Runs before a feature branch is checked out.
    fn before_checkout(&self) -> impl Future<Output = Result<(), StackedError>> + Send {
        async { Ok(()) }
    }

    /// What the forge calls a change request.
    fn change_request_label(&self, _cwd: &Path) -> impl Future<Output = &'static str> + Send {
        async { "PR" }
    }

    /// Fails before anything is committed when a pull request would be opened from its base.
    fn check_pull_request_head(
        &self,
        _cwd: &Path,
        _branch: &str,
        _cancel: &CancellationToken,
    ) -> impl Future<Output = Result<(), StackedError>> + Send {
        async { Ok(()) }
    }

    /// The pull request step.
    fn open_pull_request(
        &self,
        request: PullRequestRequest<'_>,
        events: &(dyn Fn(Event) + Send + Sync),
        cancel: &CancellationToken,
    ) -> impl Future<Output = Result<PrStep, StackedError>> + Send;

    /// Runs after a push that sent commits.
    fn after_push(&self, _cwd: &Path, _branch: &str) -> impl Future<Output = ()> + Send {
        async {}
    }

    /// `None` when status cannot be read.
    fn final_checkout(&self, _cwd: &Path) -> impl Future<Output = Option<FinalCheckout>> + Send {
        async { None }
    }

    /// The URL of the branch's open pull request, if the forge knows one.
    fn open_pull_request_url(&self, _cwd: &Path) -> impl Future<Output = Option<String>> + Send {
        async { None }
    }

    /// The checkout changed; cached status is stale.
    fn invalidate_status(&self, _cwd: &Path) -> impl Future<Output = ()> + Send {
        async {}
    }
}

struct Suggestion {
    subject: String,
    body: String,
    branch: Option<String>,
}

struct Committed {
    step: CommitStep,
    index_sync_failed: bool,
}

struct Action<'a, H> {
    driver: &'a CommitDriver,
    host: &'a H,
    input: &'a StackedInput,
    cwd: &'a Path,
    events: Option<&'a ActionSink<'a>>,
    cancel: &'a CancellationToken,
    phase: Option<Phase>,
    created_branch: Option<String>,
}

fn emit(events: Option<&ActionSink<'_>>, input: &StackedInput, event: Event) {
    if let Some(events) = events {
        events(&ActionEvent {
            action_id: input.action_id.clone(),
            cwd: input.cwd.clone(),
            action: input.action,
            event,
        });
    }
}

/// Commits, pushes and opens a pull request, as far as the action asks.
///
/// # Errors
/// The first step that fails, after an `action_failed` event.
pub async fn run_stacked_action<H: StackedHost>(
    driver: &CommitDriver,
    host: &H,
    input: &StackedInput,
    events: Option<&ActionSink<'_>>,
    cancel: &CancellationToken,
) -> Result<StackedResult, StackedError> {
    let cwd = Path::new(&input.cwd);
    let mut action = Action {
        driver,
        host,
        input,
        cwd,
        events,
        cancel,
        phase: None,
        created_branch: None,
    };
    let result = action.run().await;
    host.invalidate_status(cwd).await;
    if let Err(error) = &result {
        action.emit(Event::ActionFailed {
            phase: action.phase,
            message: error.to_string(),
            created_branch: action.created_branch.clone(),
        });
    }
    result
}

impl<H: StackedHost> Action<'_, H> {
    fn emit(&self, event: Event) {
        emit(self.events, self.input, event);
    }

    fn start(&mut self, phase: Phase, label: impl Into<String>) {
        self.phase = Some(phase);
        self.emit(Event::PhaseStarted {
            phase,
            label: label.into(),
            created_branch: None,
        });
    }

    fn refuse(&self, operation: &'static str, detail: String) -> StackedError {
        StackedError::Manager {
            operation,
            cwd: self.input.cwd.clone(),
            detail,
        }
    }

    fn moved(&self, operation: &'static str, from: &str) -> StackedError {
        self.refuse(
            operation,
            format!(
                "{from} is no longer checked out at {}. Nothing was changed.",
                self.input.cwd
            ),
        )
    }

    async fn run(&mut self) -> Result<StackedResult, StackedError> {
        let input = self.input;
        let action = input.action;
        let wants_pr = action.opens_pull_request();
        // A feature branch moves the checkout on purpose; otherwise later steps keep the same one.
        let step_branch = input
            .expected_branch
            .as_deref()
            .filter(|_| !input.feature_branch);

        let lease = self.host.lease_local_changes(self.cwd).await;
        let status = self.host.status(self.cwd, self.cancel).await?;
        let wants_push = match action {
            StackedAction::Push | StackedAction::CommitPush | StackedAction::CommitPushPr => true,
            StackedAction::CreatePr => !status.has_upstream || self.needs_push(&status).await,
            StackedAction::Commit => false,
        };
        if input.feature_branch && !action.commits() {
            return Err(self.refuse(
                "runStackedAction",
                "Feature-branch checkout is only supported for commit actions.".to_owned(),
            ));
        }
        let phases = [
            (input.feature_branch, Phase::Branch),
            (action.commits(), Phase::Commit),
            (wants_push, Phase::Push),
            (wants_pr, Phase::Pr),
        ]
        .into_iter()
        .filter_map(|(wanted, phase)| wanted.then_some(phase))
        .collect();
        self.emit(Event::ActionStarted { phases });

        if !input.feature_branch && status.branch.is_none() {
            let cannot = if wants_push {
                Some("Cannot push from detached HEAD.")
            } else {
                wants_pr.then_some("Cannot create a pull request from detached HEAD.")
            };
            if let Some(detail) = cannot {
                return Err(self.refuse("runStackedAction", detail.to_owned()));
            }
        }
        if let Some(expected) = &input.expected_branch
            && status.branch.as_ref() != Some(expected)
        {
            return Err(self.moved("runStackedAction", expected));
        }

        let mut branch_step = BranchStep {
            status: BranchStatus::SkippedNotRequested,
            name: None,
        };
        let mut suggestion = None;
        if input.feature_branch {
            self.start(Phase::Branch, "Preparing feature branch...");
            let (name, resolved) = self.feature_branch(status.branch.as_deref()).await?;
            branch_step = BranchStep {
                status: BranchStatus::Created,
                name: Some(name),
            };
            suggestion = Some(resolved);
        }
        let current_branch = branch_step.name.clone().or_else(|| status.branch.clone());
        let label = if wants_pr {
            self.host.change_request_label(self.cwd).await
        } else {
            "PR"
        };
        // Status can miss the default branch, so check before anything is committed to it.
        if wants_pr
            && !input.feature_branch
            && let Some(branch) = &status.branch
        {
            self.host
                .check_pull_request_head(self.cwd, branch, self.cancel)
                .await?;
        }
        let commit = if action.commits() {
            self.phase = Some(Phase::Commit);
            self.commit(current_branch.as_deref(), suggestion, step_branch)
                .await?
        } else {
            Committed {
                step: CommitStep {
                    status: CommitStatus::SkippedNotRequested,
                    commit_sha: None,
                    subject: None,
                },
                index_sync_failed: false,
            }
        };
        drop(lease);

        let push = if wants_push {
            self.start(Phase::Push, "Pushing...");
            // The request is opened for the pushed branch, so push it by name.
            let expected = step_branch.or_else(|| current_branch.as_deref().filter(|_| wants_pr));
            self.push(current_branch.as_deref(), expected).await?
        } else {
            PushStep {
                status: PushStepStatus::SkippedNotRequested,
                branch: None,
                upstream_branch: None,
                set_upstream: None,
                push_remote: None,
            }
        };

        let pr = if wants_pr {
            self.start(Phase::Pr, format!("Preparing {label}..."));
            let request = PullRequestRequest {
                cwd: self.cwd,
                branch: current_branch.as_deref(),
                push: &push,
                thread_id: input.thread_id.as_deref(),
                project_id: input.project_id.as_deref(),
            };
            let events = self.events;
            let forward = move |event| emit(events, input, event);
            self.host
                .open_pull_request(request, &forward, self.cancel)
                .await?
        } else {
            PrStep::default()
        };

        let mut toast = self.toast(&branch_step, &commit.step, &push, &pr).await;
        if commit.index_sync_failed {
            toast.description = Some(INDEX_SYNC_FAILED.to_owned());
        }
        let result = StackedResult {
            action,
            branch: branch_step,
            commit: commit.step,
            push,
            pr,
            toast,
        };
        self.emit(Event::ActionFinished {
            result: Box::new(result.clone()),
        });
        Ok(result)
    }

    /// Whether opening a pull request has to push first although there is an upstream.
    async fn needs_push(&self, status: &CheckoutStatus) -> bool {
        let Some(branch) = &status.branch else {
            return false;
        };
        if status.ahead_count > 0 {
            return true;
        }
        // A current upstream says nothing about a separate push remote, which may lack HEAD.
        self.driver
            .resolve_push_target(self.cwd, branch, true, self.cancel)
            .await
            .ok()
            .flatten()
            .is_some_and(|target| target.via_push_remote)
    }

    /// The commit message, typed or generated; `None` when there is nothing to commit.
    async fn suggest(
        &self,
        branch: Option<&str>,
        include_branch: bool,
    ) -> Result<Option<Suggestion>, StackedError> {
        let input = self.input;
        let custom = input.commit_message.as_deref().and_then(parse_message);
        let detail = if custom.is_some() {
            PatchDetail::SummaryOnly
        } else {
            PatchDetail::WithPatch
        };
        let Some(context) = self
            .driver
            .prepare_commit_context(self.cwd, input.file_paths.as_deref(), detail, self.cancel)
            .await?
        else {
            return Ok(None);
        };
        if let Some((subject, body)) = custom {
            return Ok(Some(Suggestion {
                branch: include_branch.then(|| feature_branch_name(&subject)),
                subject,
                body,
            }));
        }
        let request = CommitMessageRequest {
            cwd: self.cwd,
            branch,
            staged_summary: limit(&context.staged_summary, SUMMARY_LIMIT),
            staged_patch: limit(&context.staged_patch, PATCH_LIMIT),
            include_branch,
            thread_id: input.thread_id.as_deref(),
            project_id: input.project_id.as_deref(),
        };
        let generated = self
            .host
            .generate_commit_message(request, self.cancel)
            .await?;
        Ok(Some(sanitize_message(generated)))
    }

    async fn commit(
        &mut self,
        branch: Option<&str>,
        resolved: Option<Suggestion>,
        expected_branch: Option<&str>,
    ) -> Result<Committed, StackedError> {
        let input = self.input;
        let skipped = Committed {
            step: CommitStep {
                status: CommitStatus::SkippedNoChanges,
                commit_sha: None,
                subject: None,
            },
            index_sync_failed: false,
        };
        let custom = input.commit_message.as_deref().and_then(parse_message);
        let on_new_branch = resolved.is_some();
        let unverified = !on_new_branch && custom.is_some();
        let suggestion = match resolved.or_else(|| {
            custom.map(|(subject, body)| Suggestion {
                subject,
                body,
                branch: None,
            })
        }) {
            Some(suggestion) => Some(suggestion),
            None => {
                if input.commit_message.is_none() {
                    self.start(Phase::Commit, "Generating commit message...");
                }
                self.suggest(branch, false).await?
            }
        };
        let Some(suggestion) = suggestion else {
            return Ok(skipped);
        };
        self.emit(Event::PhaseStarted {
            phase: Phase::Commit,
            label: "Committing...".to_owned(),
            created_branch: branch.filter(|_| on_new_branch).map(str::to_owned),
        });

        let events = self.events;
        let hook = Mutex::new(None::<String>);
        let current = || hook.lock().unwrap_or_else(PoisonError::into_inner);
        let progress = |progress: CommandProgress<'_>| match progress {
            CommandProgress::Output { stream, line } => {
                if let Some(text) = sanitize_progress(line) {
                    let event = Event::HookOutput {
                        hook_name: current().clone(),
                        stream: match stream {
                            OutputStream::Stdout => "stdout",
                            OutputStream::Stderr => "stderr",
                        },
                        text,
                    };
                    emit(events, input, event);
                }
            }
            CommandProgress::HookStarted(name) => {
                *current() = Some(name.to_owned());
                let event = Event::HookStarted {
                    hook_name: name.to_owned(),
                };
                emit(events, input, event);
            }
            CommandProgress::HookFinished(finished) => {
                current().take_if(|name| *name == finished.hook_name);
                let event = Event::HookFinished {
                    hook_name: finished.hook_name.clone(),
                    exit_code: finished.exit_code,
                    duration_ms: Some(finished.duration_ms),
                };
                emit(events, input, event);
            }
        };
        let options = CommitOptions {
            timeout: COMMIT_TIMEOUT,
            progress: events.is_some().then_some(&progress),
            expected_branch,
            stage: Some(CommitStage {
                file_paths: input.file_paths.as_deref(),
                unverified,
            }),
        };
        let committed = self
            .driver
            .commit(
                self.cwd,
                &suggestion.subject,
                &suggestion.body,
                options,
                self.cancel,
            )
            .await;
        let committed = match committed {
            Ok(committed) => committed,
            Err(DriverError::NothingToCommit { .. }) => return Ok(skipped),
            Err(error) => return Err(error.into()),
        };
        // Git does not report the end of a hook it was not traced through.
        if let Some(hook_name) = current().take() {
            let event = Event::HookFinished {
                hook_name,
                exit_code: Some(0),
                duration_ms: None,
            };
            emit(events, input, event);
        }
        Ok(Committed {
            step: CommitStep {
                status: CommitStatus::Created,
                commit_sha: Some(committed.commit_sha),
                subject: Some(suggestion.subject),
            },
            index_sync_failed: committed.index_sync_failed,
        })
    }

    async fn push(
        &self,
        branch: Option<&str>,
        expected_branch: Option<&str>,
    ) -> Result<PushStep, StackedError> {
        let state = self.host.push_state(self.cwd, self.cancel).await?;
        let options = PushOptions {
            remote_name: None,
            expected_branch,
        };
        let pushed = self
            .driver
            .push_current_branch(self.cwd, &state, branch, options, self.cancel)
            .await?;
        let status = match pushed.status {
            PushStatus::Pushed => PushStepStatus::Pushed,
            PushStatus::SkippedUpToDate => PushStepStatus::SkippedUpToDate,
        };
        if status == PushStepStatus::Pushed {
            self.host.after_push(self.cwd, &pushed.branch).await;
        }
        Ok(PushStep {
            status,
            branch: Some(pushed.branch),
            upstream_branch: pushed.upstream_branch,
            set_upstream: pushed.set_upstream,
            push_remote: pushed.push_remote,
        })
    }

    /// The commit ref HEAD points at, to notice a checkout that moved; `None` when unborn.
    async fn start_point(&self, branch: Option<&str>) -> Option<String> {
        let call = Call::new(
            "GitManager.readStartPoint",
            self.cwd,
            ["rev-parse", "--verify", "--end-of-options", "HEAD^{commit}"],
        );
        let output = self.driver.run(call, self.cancel).await.ok()?;
        Some(match branch {
            Some(branch) => format!("refs/heads/{branch}"),
            None => js_trim(&output.stdout).to_owned(),
        })
    }

    async fn current_branch(&self) -> Result<Option<String>, DriverError> {
        self.driver
            .current_branch("GitVcsDriver.readCurrentBranch", self.cwd, self.cancel)
            .await
    }

    async fn feature_branch(
        &mut self,
        branch: Option<&str>,
    ) -> Result<(String, Suggestion), StackedError> {
        const OPERATION: &str = "runFeatureBranchStep";
        let start_point = self.start_point(branch).await;
        let Some(suggestion) = self.suggest(branch, true).await? else {
            return Err(self.refuse(
                OPERATION,
                "Cannot create a feature branch because there are no changes to commit.".to_owned(),
            ));
        };
        let preferred = suggestion
            .branch
            .clone()
            .unwrap_or_else(|| feature_branch_name(&suggestion.subject));
        let existing = self.host.local_branch_names(self.cwd, self.cancel).await?;
        let unborn = branch.filter(|_| start_point.is_none());
        let name = unused_feature_branch_name(
            existing.iter().map(String::as_str).chain(unborn),
            &preferred,
        );

        self.host.before_checkout().await?;
        // Something else can switch HEAD while the name is generated.
        let checked_out = self.current_branch().await?;
        if checked_out.as_deref() != branch
            || self.start_point(checked_out.as_deref()).await != start_point
        {
            return Err(self.moved(OPERATION, branch.unwrap_or("The starting commit")));
        }
        let switched = match &start_point {
            Some(start_point) => {
                self.host
                    .create_and_switch(self.cwd, &name, start_point, self.cancel)
                    .await
            }
            None => {
                let call = Call::new(
                    "GitManager.runFeatureBranchStep.unbornCheckout",
                    self.cwd,
                    ["checkout", "-b", name.as_str(), "--"],
                )
                .timeout(None);
                self.driver
                    .run(call, self.cancel)
                    .await
                    .map(drop)
                    .map_err(StackedError::from)
            }
        };
        // A failing post-checkout hook can leave HEAD on the new branch.
        let created = switched.is_ok()
            || self
                .current_branch()
                .await
                .is_ok_and(|current| current.as_deref() == Some(name.as_str()));
        if created {
            self.created_branch = Some(name.clone());
        }
        switched?;
        Ok((name, suggestion))
    }

    async fn toast(
        &self,
        branch: &BranchStep,
        commit: &CommitStep,
        push: &PushStep,
        pr: &PrStep,
    ) -> Toast {
        let action = self.input.action;
        let label = self.host.change_request_label(self.cwd).await;
        let short_sha = commit
            .commit_sha
            .as_deref()
            .map(|sha| sha.get(..7).unwrap_or(sha));
        let opened = pr.status != PrStatus::SkippedNotRequested;
        let pushed = push.status == PushStepStatus::Pushed;
        let (title, description) = if opened {
            let verb = if pr.status == PrStatus::Created {
                "Created"
            } else {
                "Opened"
            };
            let number = pr
                .number
                .filter(|number| *number != 0)
                .map_or_else(String::new, |number| format!(" #{number}"));
            (format!("{verb} {label}{number}"), pr.title.as_deref())
        } else if pushed {
            let commit_part = short_sha.map_or_else(String::new, |sha| format!(" {sha}"));
            let branch_part = push
                .upstream_branch
                .as_deref()
                .or(push.branch.as_deref())
                .filter(|branch| !branch.is_empty())
                .map_or_else(String::new, |branch| format!(" to {branch}"));
            (
                format!("Pushed{commit_part}{branch_part}"),
                commit.subject.as_deref(),
            )
        } else if commit.status == CommitStatus::Created {
            let title = short_sha.map_or_else(
                || "Committed changes".to_owned(),
                |sha| format!("Committed {sha}"),
            );
            (title, commit.subject.as_deref())
        } else {
            ("Done".to_owned(), None)
        };

        let checkout = match action {
            StackedAction::Commit => None,
            _ => self.host.final_checkout(self.cwd).await,
        };
        let is_default = checkout.is_some_and(|checkout| checkout.is_default_branch);
        let pushes_only = matches!(action, StackedAction::Push | StackedAction::CommitPush);
        let pr_url = pr.url.clone().filter(|url| opened && !url.is_empty());
        let looks_up = pushes_only
            && pushed
            && branch.status != BranchStatus::Created
            && !is_default
            && pr_url.is_none()
            && checkout.is_some_and(|checkout| checkout.has_upstream);
        let existing = if looks_up {
            self.host.open_pull_request_url(self.cwd).await
        } else {
            None
        };
        let url = existing.or(pr_url).filter(|url| !url.is_empty());

        let cta = if action == StackedAction::Commit && commit.status == CommitStatus::Created {
            ToastCta::RunAction {
                label: "Push".to_owned(),
                action: ToastAction {
                    kind: StackedAction::Push,
                },
            }
        } else if let Some(url) =
            url.filter(|_| action != StackedAction::Commit && (!is_default || opened))
        {
            ToastCta::OpenPr {
                label: format!("View {label}"),
                url,
            }
        } else if pushes_only && pushed && checkout.is_some() && !is_default {
            ToastCta::RunAction {
                label: format!("Create {label}"),
                action: ToastAction {
                    kind: StackedAction::CreatePr,
                },
            }
        } else {
            ToastCta::None
        };
        Toast {
            title,
            description: description.and_then(truncate),
            cta,
        }
    }
}

fn truncate(text: &str) -> Option<String> {
    if text.is_empty() {
        None
    } else if utf16_len(text) <= TOAST_DESCRIPTION_LIMIT {
        Some(text.to_owned())
    } else {
        let prefix = grapheme_prefix(text, TOAST_DESCRIPTION_LIMIT - 3);
        Some(format!("{}...", js_trim_end(prefix)))
    }
}

fn limit(text: &str, units: usize) -> String {
    if utf16_len(text) <= units {
        text.to_owned()
    } else {
        format!("{}\n\n[truncated]", &text[..utf16_floor(text, units)])
    }
}

/// Subject and body of a typed message.
fn parse_message(raw: &str) -> Option<(String, String)> {
    let normalized = raw.replace("\r\n", "\n");
    let normalized = js_trim(&normalized);
    let (first, rest) = normalized.split_once('\n').unwrap_or((normalized, ""));
    let subject = js_trim(first);
    if subject.is_empty() {
        return None;
    }
    let body = js_trim_end(crate::commit::without_leading_blank_lines(rest));
    Some((subject.to_owned(), body.to_owned()))
}

/// Fits generated text to what a commit subject allows.
fn sanitize_message(generated: GeneratedCommitMessage) -> Suggestion {
    static CAPITALIZED: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r"^([a-z]+(?:\([^)\n]*\))?!?: )([A-Z][a-z]*)").ok());
    let first = js_trim(&generated.subject)
        .split('\n')
        .next()
        .unwrap_or_default();
    let mut subject = js_trim(js_trim(first).trim_end_matches('.')).to_owned();
    // A backstop for models that ignore the preset's lowercase instruction; names like GitHub,
    // where more letters follow the word, are left alone.
    if generated.conventional_commits
        && let Some(found) = CAPITALIZED.as_ref().and_then(|re| re.captures(&subject))
        && let Some(word) = found.get(2)
        && !subject[word.end()..].starts_with(|c: char| c.is_ascii_alphanumeric())
    {
        let range = word.range();
        let lowered = word.as_str().to_ascii_lowercase();
        subject.replace_range(range, &lowered);
    }
    let cut = js_trim_end(&subject[..utf16_floor(&subject, SUBJECT_LIMIT)]);
    Suggestion {
        subject: if cut.is_empty() {
            "Update project files".to_owned()
        } else {
            cut.to_owned()
        },
        body: js_trim(&generated.body).to_owned(),
        branch: generated.branch,
    }
}

/// A hook's output line as plain text; `None` when nothing is left.
fn sanitize_progress(line: &str) -> Option<String> {
    // Node's `stripVTControlCharacters`.
    static CONTROL: LazyLock<Option<Regex>> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?:\x1b\][\s\S]*?(?:\x07|\x1b\x5c|\x{9c}))",
            r"|[\x1b\x{9b}][\[\]()#;?]*(?:[0-9]{1,4}(?:[;:][0-9]{0,4})*)?",
            r"[0-9A-PR-TZcf-nq-uy=><~]"
        ))
        .ok()
    });
    let plain = match CONTROL.as_ref() {
        Some(control) => control.replace_all(line, ""),
        None => line.into(),
    };
    let text = js_trim(&plain);
    if text.is_empty() {
        None
    } else if utf16_len(text) <= PROGRESS_TEXT_LIMIT {
        Some(text.to_owned())
    } else {
        Some(js_trim_end(grapheme_prefix(text, PROGRESS_TEXT_LIMIT)).to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The expected values are what Node's `stripVTControlCharacters` returns.
    #[test]
    fn strips_control_sequences_as_node_does() {
        for (line, plain) in [
            ("a\x1b[31mb", "ab"),
            ("a\x1b[38:5:1mb", "ab"),
            ("a\x1b]0;title\x07b", "ab"),
            ("a\x1b]8;;http://x\x1b\\link\x1b]8;;\x1b\\b", "alinkb"),
            ("a\x1b(Bb", "ab"),
            ("a\x1b[?25lb", "ab"),
            ("a\x1b7b", "ab"),
            ("a\x1bPqzz\x1b\\b", "aqzz\x1b\\b"),
            ("a\x1b[12345mb", "amb"),
            ("a\u{9b}31mb", "ab"),
        ] {
            assert_eq!(sanitize_progress(line).as_deref(), Some(plain), "{line:?}");
        }
        assert_eq!(sanitize_progress(" \x1b[0m "), None);
    }

    #[test]
    fn lowercases_only_a_conventional_description() {
        let subject = |subject: &str, conventional_commits| {
            sanitize_message(GeneratedCommitMessage {
                subject: subject.to_owned(),
                conventional_commits,
                ..GeneratedCommitMessage::default()
            })
            .subject
        };
        assert_eq!(
            subject("feat(ui)!: Add a button.", true),
            "feat(ui)!: add a button"
        );
        assert_eq!(subject("fix: GitHub login", true), "fix: GitHub login");
        assert_eq!(subject("fix: API login", true), "fix: API login");
        assert_eq!(subject("fix: Add it", false), "fix: Add it");
        assert_eq!(subject(" \n ", true), "Update project files");
        let long = format!("{}\u{1f600}tail", "x".repeat(71));
        assert_eq!(subject(&long, false), "x".repeat(71));
    }
}
