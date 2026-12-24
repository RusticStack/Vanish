//! The outbox workers and what they run (`EffectWorker.ts`, the claim rules of
//! `EffectOutbox.ts`, `ProviderTurnStartService.ts`, `ProviderTurnControlService.ts`,
//! `Checkpoint*Service.ts`, cleanup).

mod checkpoint;
mod cleanup;
mod control;
mod delivery;
mod host;
pub(crate) mod isolation;
pub mod launches;
mod prompt;
pub(crate) use prompt::delegated_completion_text;
mod rollback;
mod start_context;
mod title;
mod turn_start;
pub mod worker;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use tokio::task::JoinSet;
use vanish_contracts::{ModelSelection, OrchestrationV2AppThread, RunId, ThreadId};
use vanish_git::Git;
use vanish_git::checkpoint::Checkpoints;

pub use checkpoint::nested_paths as nested_checkpoint_paths;
pub use host::{
    Hold, Host, PromptCommandResult, RepositoryFolder, TitleForkSource, TitleRequest,
    WorkspaceFailure,
};
pub use launches::Launches;
pub use worker::{Failure, LaunchSlot};

use crate::Env;
use crate::dispatch::CommandSink;
use crate::model::{
    BoxFuture, Command, Effect, EffectLane, EffectRequest, Error, PolicyInput, ProjectRecord,
    ResolveRuntimePolicy, RuntimePolicy,
};
use crate::sessions::Sessions;
use crate::{react, recovery};

/// The folder of the refs a checkpoint scope's turns are kept under, ending in `/`.
#[must_use]
pub fn checkpoint_refs_of(scope_id: &vanish_contracts::CheckpointScopeId) -> String {
    checkpoint::scope_ref(scope_id, "ordinal/")
}

/// The lane's limits: at most `running` effects at once, `hard_cap` including those that
/// wait for a slot, which give up their place after `slot_wait` (DESIGN.md section 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LaneLimits {
    pub running: usize,
    pub hard_cap: usize,
    pub slot_wait: std::time::Duration,
}

#[must_use]
pub const fn lane_limits(lane: EffectLane) -> LaneLimits {
    let (running, hard_cap, slot_wait) = match lane {
        EffectLane::Control => (8, 16, 30),
        EffectLane::Turns => (20, 64, 10),
        EffectLane::Titles => (3, 3, 30),
        EffectLane::Housekeeping => (4, 8, 30),
    };
    LaneLimits {
        running,
        hard_cap,
        slot_wait: std::time::Duration::from_secs(slot_wait),
    }
}

/// Runs what commands queued in the outbox. Clones share everything.
#[derive(Clone)]
pub struct Effects {
    inner: Arc<Inner>,
}

struct Inner {
    env: Env,
    sessions: Arc<Sessions>,
    commands: Arc<dyn CommandSink>,
    host: Arc<dyn Host>,
    policy: Arc<dyn ResolveRuntimePolicy>,
    checkpoints: Checkpoints,
    git: Git,
    folders: checkpoint::Folders,
    launches: Arc<Launches>,
    passes: Arc<AtomicU64>,
}

impl Effects {
    #[must_use]
    // What the server hands over once, at start.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        env: Env,
        sessions: Arc<Sessions>,
        commands: Arc<dyn CommandSink>,
        host: Arc<dyn Host>,
        policy: Arc<dyn ResolveRuntimePolicy>,
        checkpoints: Checkpoints,
        git: Git,
        launches: Arc<Launches>,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                env,
                sessions,
                commands,
                host,
                policy,
                checkpoints,
                git,
                folders: checkpoint::Folders::default(),
                launches,
                passes: Arc::default(),
            }),
        }
    }

    /// Claims and runs effects until the future is dropped. Call
    /// [`crate::store::Tx::reconcile_after_process_loss`] first.
    pub async fn run(&self) {
        // Beside the lanes: what cannot be cleared, or takes long, holds up no message.
        let mut left_over = JoinSet::new();
        let this = self.clone();
        left_over.spawn(async move { this.purge_left_over().await });
        worker::Worker {
            store: self.inner.env.store.clone(),
            clock: Arc::clone(&self.inner.env.clock),
            execute: Arc::new(self.clone()),
            passes: Arc::clone(&self.inner.passes),
        }
        .run(lane_limits)
        .await;
    }

    /// The runtime policy of a thread. It looks at folders and may run git or read the store
    /// itself, so it runs on a thread of its own and never inside a read of the store.
    async fn runtime_policy(
        &self,
        thread: OrchestrationV2AppThread,
        model_selection: ModelSelection,
        project: Option<ProjectRecord>,
    ) -> Result<RuntimePolicy, Error> {
        let policy = Arc::clone(&self.inner.policy);
        let thread_id = thread.id.clone();
        tokio::task::spawn_blocking(move || {
            policy.resolve(PolicyInput {
                thread: &thread,
                model_selection: &model_selection,
                project: project.as_ref(),
                include_workspace: true,
            })
        })
        .await
        .map_err(|error| Error::Projection {
            thread_id,
            cause: Some(error.to_string()),
        })?
    }

    /// How often a lane looked for work: unchanged while the server is idle.
    #[must_use]
    pub fn passes(&self) -> u64 {
        self.inner.passes.load(Ordering::Relaxed)
    }

    /// Runs one claimed effect without marking it. `will_retry` is false on the last attempt.
    pub async fn execute(&self, effect: &Effect, will_retry: bool) -> Result<(), Failure> {
        self.run_one(effect, will_retry, None).await
    }

    async fn run_one(
        &self,
        effect: &Effect,
        will_retry: bool,
        slot: Option<LaunchSlot>,
    ) -> Result<(), Failure> {
        let thread_id = &effect.thread_id;
        match &effect.request {
            EffectRequest::ProviderTurnStart { run_id } => {
                self.start_run(thread_id, run_id, will_retry, slot).await
            }
            EffectRequest::ProviderTurnRestart { run_id, .. } => {
                self.interrupt_for_restart(effect).await?;
                self.start_run(thread_id, run_id, will_retry, slot).await
            }
            EffectRequest::ProviderRuntimeContinue {
                source_run_id,
                process_loss_count,
                cause,
            } => {
                let sent = recovery::continue_restarted_run(
                    &self.inner.env,
                    self.inner.commands.as_ref(),
                    thread_id,
                    source_run_id,
                    *process_loss_count,
                    cause.as_deref(),
                )
                .await;
                // The parent of a delegated task hears of it, unless another attempt follows.
                if sent.is_ok() || !will_retry {
                    self.recover_delegated(thread_id, Some(source_run_id), None)
                        .await?;
                }
                Ok(sent?)
            }
            EffectRequest::DelegatedTasksStop { reason } => Ok(react::stop_delegated_tasks(
                &self.inner.env,
                self.inner.commands.as_ref(),
                thread_id,
                &effect.command_id,
                reason.as_deref(),
            )
            .await?),
            EffectRequest::ThreadTitleGenerate { kind } => self.generate_title(effect, kind).await,
            EffectRequest::ProviderSessionDetach {
                provider_session_id,
                detail,
                handoff_run_id,
                ..
            } => {
                self.detach_session(
                    thread_id,
                    provider_session_id,
                    detail.clone(),
                    handoff_run_id.as_ref(),
                )
                .await
            }
            EffectRequest::ThreadContentPurge => self.purge(thread_id).await,
            EffectRequest::AttachmentCleanup {
                attachment_ids,
                skip_referenced,
            } => {
                self.cleanup_attachments(thread_id, attachment_ids, skip_referenced == &Some(true))
                    .await
            }
            EffectRequest::ProviderThreadRollback {
                restore_files,
                provider_thread_id,
                checkpoint_id,
                scope_id,
            } => {
                let rewind = rollback::Rewind {
                    provider_thread_id: provider_thread_id.clone(),
                    checkpoint_id: checkpoint_id.clone(),
                    scope_id: scope_id.clone(),
                    restore_files: restore_files != &Some(false),
                };
                self.rollback(effect, rewind, will_retry).await
            }
            EffectRequest::ProviderTurnInterrupt { .. } => self.interrupt(effect).await,
            EffectRequest::ProviderSessionApplyModelSelection {
                provider_session_id,
                provider_thread_id,
                model_selection,
            } => {
                self.apply_model_selection(
                    thread_id,
                    provider_session_id,
                    provider_thread_id,
                    model_selection,
                )
                .await
            }
            EffectRequest::ProviderSessionApplyThreadTitle { title } => {
                self.apply_thread_title(thread_id, title).await
            }
            EffectRequest::RuntimeRequestRespond { .. } => self.respond(effect, will_retry).await,
            EffectRequest::ProviderTurnSteer { .. } => self.steer(effect).await,
            EffectRequest::CheckpointCapture { run_id, scope_id } => {
                self.capture_checkpoint(thread_id, run_id, scope_id).await?;
                // Also after a retry, so that a missed run update cannot lose the completion.
                Ok(self
                    .recover_delegated(thread_id, None, Some(run_id))
                    .await?)
            }
            EffectRequest::ScheduledTasksCleanup => {
                Ok(self.inner.host.cleanup_scheduled_tasks(thread_id).await?)
            }
            EffectRequest::TerminalCleanup => {
                Ok(self.inner.host.cleanup_terminals(thread_id).await?)
            }
            EffectRequest::PreviewCleanup => {
                Ok(self.inner.host.cleanup_previews(thread_id).await?)
            }
        }
    }

    async fn recover_delegated(
        &self,
        thread_id: &ThreadId,
        source_run_id: Option<&RunId>,
        completed_run_id: Option<&RunId>,
    ) -> Result<(), Error> {
        react::recover_delegated_task(
            &self.inner.env,
            &self.inner.sessions,
            self.inner.commands.as_ref(),
            thread_id,
            source_run_id,
            completed_run_id,
        )
        .await
    }

    async fn dispatch(&self, command: serde_json::Value) -> Result<(), Error> {
        let command: Command =
            serde_json::from_value(command).map_err(|error| Error::StoredRecord {
                table: "command",
                cause: error.to_string(),
            })?;
        self.inner.commands.dispatch(command).await?;
        Ok(())
    }
}

impl worker::Execute for Effects {
    fn execute<'a>(
        &'a self,
        effect: &'a Effect,
        will_retry: bool,
        slot: Option<LaunchSlot>,
    ) -> BoxFuture<'a, Result<(), Failure>> {
        Box::pin(self.run_one(effect, will_retry, slot))
    }

    fn quota_blocks(&self) -> BoxFuture<'_, Vec<(String, Option<String>)>> {
        let blocks = self.inner.launches.quota_blocks();
        Box::pin(async move { blocks })
    }

    fn quota_changed(&self) -> BoxFuture<'_, ()> {
        Box::pin(self.inner.launches.quota_changed())
    }

    fn fail_starting_run<'a>(&'a self, effect: &'a Effect) -> BoxFuture<'a, Result<(), Failure>> {
        Box::pin(async move {
            let Some(run_id) = worker::starting_run(&effect.request) else {
                return Ok(());
            };
            let message = match effect.request {
                EffectRequest::ProviderSessionDetach { .. } => {
                    "The previous provider did not release this conversation. Wait a moment and try again."
                }
                _ => turn_start::START_GAVE_UP,
            };
            self.fail_start(&effect.thread_id, run_id, message).await
        })
    }
}
