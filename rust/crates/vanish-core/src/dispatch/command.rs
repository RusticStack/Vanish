//! One thread command: locks, receipt, decision, commit and what follows it
//! (`dispatchWithReceipt`, `dispatchCommandWithReceipt`, `ThreadCommandExecutor.ts`).

use tokio::sync::OwnedMutexGuard;
use vanish_contracts::{
    CommandId, OrchestrationV2Command as Client,
    OrchestrationV2CommandMessageDispatchDispatchMode as DispatchMode,
    OrchestrationV2RunStatus as RunStatus, OrchestrationV2ThreadForkSourcePoint as SourcePoint,
    RunId, ThreadId,
};

use super::context::{self, Transient};
use super::locks::KeyedGuard;
use super::{Dispatcher, StartQueued};
use crate::decide::{self, Decision, View, items::TurnItemExt, metadata, policy};
use crate::model::{
    Command, CommandReceipt, Commit, DispatchOptions, DispatchResult, DomainEvent, Error, EventExt,
    ReceiptStatus, Rejection, ServerCommand,
};
use crate::store::reads;
use vanish_setup::WorkspaceRetry;

/// What a command carries that is only known to whoever sends it.
#[derive(Default)]
pub(super) struct Waiting {
    /// The run a stop before the last restart left to interrupt.
    pub restart_stop: Option<RunId>,
    /// The thread was stopped while this workspace retry waited.
    pub retry_stopped: bool,
}

fn is_active(status: &RunStatus) -> bool {
    matches!(
        status,
        RunStatus::Preparing | RunStatus::Starting | RunStatus::Running | RunStatus::Waiting
    )
}

/// The locks one command holds until it has committed.
#[derive(Default)]
struct Locked {
    deletion: Option<OwnedMutexGuard<()>>,
    keys: Vec<KeyedGuard>,
}

enum Written {
    /// The command id was used; answer from its receipt.
    Seen(CommandReceipt),
    Accepted(DispatchResult),
}

fn client(command: &Command) -> Option<&Client> {
    match command {
        Command::Client(command) => Some(command),
        Command::Server(_) => None,
    }
}

fn server(command: &Command) -> Option<&ServerCommand> {
    match command {
        Command::Server(command) => Some(command),
        Command::Client(_) => None,
    }
}

impl Dispatcher {
    /// Decides and commits one command. A command id that was used before gets the stored
    /// answer.
    ///
    /// # Errors
    ///
    /// Why the command was refused, or could not be stored.
    pub async fn dispatch_with(
        &self,
        command: Command,
        options: DispatchOptions,
    ) -> Result<DispatchResult, Error> {
        self.await_source_capture(&command).await?;
        self.ensure_launch_worktree(&command).await?;
        let locked = self.lock(&command).await?;
        let result = self
            .dispatch_locked(command, options, Waiting::default())
            .await;
        drop(locked);
        result
    }

    /// A `prepared-run.retry` that a Stop of the thread can still call off.
    pub(super) async fn dispatch_retry(
        &self,
        command: Command,
        retry: &WorkspaceRetry,
    ) -> Result<DispatchResult, Error> {
        let locked = self.lock(&command).await?;
        // Stop revokes retries under this lock, so the answer cannot change from here.
        let waiting = Waiting {
            retry_stopped: retry.is_stopped(),
            ..Waiting::default()
        };
        let result = self
            .dispatch_locked(command, DispatchOptions::default(), waiting)
            .await;
        drop(locked);
        result
    }

    /// A launch without a message prepares its worktree with no run to queue behind. A message
    /// waits for it, outside the thread lock the bind needs, rather than start in the checkout.
    async fn ensure_launch_worktree(&self, command: &Command) -> Result<(), Error> {
        let Some(Client::MessageDispatch(message)) = client(command) else {
            return Ok(());
        };
        let Some(setups) = self.state.setups.get() else {
            return Ok(());
        };
        if !matches!(
            message.dispatch_mode,
            DispatchMode::StartImmediately(_) | DispatchMode::QueueAfterActive(_)
        ) {
            return Ok(());
        }
        let thread_id = &message.thread_id;
        if setups.workspace_is_held(thread_id) && !self.has_worktree_or_run(thread_id).await? {
            setups.workspace_released(thread_id).await;
        }
        let Some(failure) = setups.workspace_failure(thread_id) else {
            return Ok(());
        };
        let id = thread_id.clone();
        let bound = self
            .env
            .store
            .read(move |conn| {
                Ok(View::new(conn)
                    .thread(&id)?
                    .is_some_and(|thread| thread.worktree_path.is_some()))
            })
            .await?;
        if bound {
            return Ok(());
        }
        Err(Error::CommandRejected {
            command_id: message.command_id.clone(),
            command_type: command.type_name(),
            cause: Some(format!(
                "This thread's worktree could not be created, so it will not run in the project's own checkout. Launch a new thread to try again. {failure}"
            )),
        })
    }

    async fn has_worktree_or_run(&self, thread_id: &ThreadId) -> Result<bool, Error> {
        let thread_id = thread_id.clone();
        self.env
            .store
            .read(move |conn| {
                let view = View::new(conn);
                let bound = view
                    .thread(&thread_id)?
                    .is_some_and(|thread| thread.worktree_path.is_some());
                Ok(bound
                    || view
                        .live_runs(&thread_id)?
                        .iter()
                        .any(|run| is_active(&run.status)))
            })
            .await
    }

    /// The latest stable run is the one with a checkpoint: a just completed run is waited for,
    /// outside the locks its capture commits under.
    async fn await_source_capture(&self, command: &Command) -> Result<(), Error> {
        let source = match client(command) {
            Some(Client::ThreadFork(fork)) => {
                matches!(fork.source_point, SourcePoint::LatestStable(_))
                    .then(|| fork.source_thread_id.clone())
            }
            Some(Client::ThreadMergeBack(merge)) => {
                matches!(merge.source_point, SourcePoint::LatestStable(_))
                    .then(|| merge.source_thread_id.clone())
            }
            _ => None,
        };
        let Some(source) = source else {
            return Ok(());
        };
        let capture = self
            .env
            .store
            .read(move |conn| {
                let view = View::new(conn);
                let Some(run) = view.latest_unqueued_run(&source)? else {
                    return Ok(None);
                };
                Ok(view
                    .awaits_checkpoint_capture(&run)?
                    .then(|| format!("effect:checkpoint.capture:{}", run.id)))
            })
            .await?;
        if let Some(effect_id) = capture {
            self.env.store.effect_settled(&effect_id).await?;
        }
        Ok(())
    }

    /// Takes the locks in one order everywhere: imports, deletion, message intake, a parent,
    /// then the command's thread and what it cascades to, parents before children.
    async fn lock(&self, command: &Command) -> Result<Locked, Error> {
        let thread_id = command.thread_id().clone();
        let mut locked = Locked::default();
        match client(command) {
            // Separate thread locks cannot serialize the check and write of a provider's id.
            Some(Client::ThreadCreate(create)) => {
                if let Some(imported) = &create.imported_native_thread {
                    let key = format!(
                        "{}/{}",
                        create.model_selection.instance_id, imported.r#ref.native_id
                    );
                    locked.keys.push(self.state.imports.lock(&key).await);
                }
            }
            // A fork holds its source's lock, so that deleting the source cannot interleave.
            Some(Client::ThreadFork(fork)) if fork.source_thread_id != thread_id => {
                let (source_id, target_id) = (fork.source_thread_id.clone(), thread_id.clone());
                let side_chat = fork.side_chat == Some(true);
                let takes_source = self
                    .env
                    .store
                    .read(move |conn| {
                        let view = View::new(conn);
                        let Some(source) = view.thread(&source_id)? else {
                            return Ok(false);
                        };
                        // Both are refused; taking their locks would invert the parent's order.
                        let nested = side_chat && source.lineage.side_chat == Some(true);
                        Ok(view.thread(&target_id)?.is_none() && !nested)
                    })
                    .await?;
                if takes_source {
                    if !side_chat {
                        // A deleted source keeps its files only for its live forks.
                        locked.deletion = Some(self.state.deletion.clone().lock_owned().await);
                    }
                    let source = self.lock_thread(&fork.source_thread_id).await;
                    locked.keys.push(source);
                }
            }
            Some(Client::ThreadDelete(_)) => {
                locked.deletion = Some(self.state.deletion.clone().lock_owned().await);
            }
            _ => {}
        }
        let message = matches!(client(command), Some(Client::MessageDispatch(_)))
            || matches!(client(command), Some(Client::ThreadMetadataUpdate(update))
                if update.continuation.is_some());
        if message {
            locked
                .keys
                .push(self.state.intake.lock(thread_id.as_str()).await);
        }
        // Follow-up intake and Stop serialize on the parent before they take the child's lock.
        if (message || matches!(client(command), Some(Client::RuntimeRequestRespond(_))))
            && let Some(parent) = self.subagent_parent(&thread_id).await?
        {
            locked.keys.push(self.lock_thread(&parent).await);
        }
        locked.keys.push(self.lock_thread(&thread_id).await);
        let cascades = matches!(
            client(command),
            Some(Client::ThreadDelete(_) | Client::ThreadArchive(_) | Client::ThreadUnarchive(_))
        );
        if cascades {
            let command = command.clone();
            let ids = self
                .env
                .store
                .read(move |conn| metadata::cascade(&View::new(conn), &command))
                .await?;
            for id in ids {
                locked.keys.push(self.lock_thread(&id).await);
            }
        }
        Ok(locked)
    }

    /// The parent of a task that runs as a thread of this app.
    async fn subagent_parent(&self, thread_id: &ThreadId) -> Result<Option<ThreadId>, Error> {
        let thread_id = thread_id.clone();
        self.env
            .store
            .read(move |conn| {
                Ok(View::new(conn).thread(&thread_id)?.and_then(|thread| {
                    let child = decide::thread_state::is_delegated_app_thread(&thread);
                    child
                        .then(|| thread.lineage.parent_thread_id.clone())
                        .flatten()
                }))
            })
            .await
    }

    pub(super) async fn receipt(
        &self,
        command_id: &CommandId,
    ) -> Result<Option<CommandReceipt>, Error> {
        let command_id = command_id.clone();
        self.env
            .store
            .read(move |conn| reads::receipt(conn, &command_id))
            .await
    }

    /// The part of a dispatch done under the command's locks.
    pub(super) async fn dispatch_locked(
        &self,
        command: Command,
        options: DispatchOptions,
        waiting: Waiting,
    ) -> Result<DispatchResult, Error> {
        if let Some(receipt) = self.receipt(command.command_id()).await? {
            return self.replay(&command, receipt).await;
        }
        // Checked again under the lock: the user may have raised the modes since the preflight.
        self.refuse_above_mode_limit(&command, &options).await?;
        self.start_queue_ahead_of(&command).await?;
        let written = self.write(command.clone(), options, waiting).await;
        let result = match written {
            Ok(Written::Seen(receipt)) => return self.replay(&command, receipt).await,
            Ok(Written::Accepted(result)) => result,
            Err(error) => return Err(self.reject(&command, error).await),
        };
        self.after_commit(&command, &result).await?;
        Ok(result)
    }

    async fn refuse_above_mode_limit(
        &self,
        command: &Command,
        options: &DispatchOptions,
    ) -> Result<(), Error> {
        let Some(limit) = options.mode_limit else {
            return Ok(());
        };
        let thread_id = command.thread_id().clone();
        let thread = self
            .env
            .store
            .read(move |conn| {
                Ok(View::new(conn)
                    .thread(&thread_id)?
                    .map(|thread| (thread.runtime_mode, thread.interaction_mode)))
            })
            .await?;
        match thread {
            Some((runtime_mode, interaction_mode)) => policy::refuse_above(
                &limit,
                command.command_id(),
                command.thread_id(),
                &runtime_mode,
                &interaction_mode,
            ),
            None => Ok(()),
        }
    }

    /// The release at a run's end can lag behind a new send: the queue starts first, so that the
    /// send waits behind it. A restart continuation resumes the ended run and must not be
    /// overtaken; a steer follow-up takes its place first and starts the queue afterwards.
    async fn start_queue_ahead_of(&self, command: &Command) -> Result<(), Error> {
        let Some(Client::MessageDispatch(message)) = client(command) else {
            return Ok(());
        };
        let overtakes = message.restart_continuation_of_run_id.is_none()
            && message.steer_follow_up_of_run_id.is_none()
            && matches!(
                message.dispatch_mode,
                DispatchMode::StartImmediately(_)
                    | DispatchMode::QueueAfterActive(_)
                    | DispatchMode::DeferStart(_)
            );
        if !overtakes {
            return Ok(());
        }
        let started = async {
            self.requeue_locked(&message.thread_id, None).await?;
            let why = StartQueued {
                latest_run_ended: true,
                ..StartQueued::default()
            };
            self.start_queued_locked(&message.thread_id, why).await
        };
        started.await.map_err(|error| Error::Dispatch {
            command_id: message.command_id.clone(),
            command_type: command.type_name(),
            cause: Some(error.receipt_message()),
        })
    }

    /// Decides and writes in one transaction.
    async fn write(
        &self,
        command: Command,
        options: DispatchOptions,
        waiting: Waiting,
    ) -> Result<Written, Error> {
        let mut facts = self.facts().await;
        let mut outside = self.outside(&command).await?;
        facts
            .missing_directories
            .extend(outside.missing_directory.take());
        let env = self.env.clone();
        // A side chat waits for its source's worktree.
        let held = match client(&command) {
            Some(Client::ThreadFork(fork)) => self.workspace_is_held(&fork.source_thread_id),
            _ => self.workspace_is_held(command.thread_id()),
        };
        let transient = Transient {
            pending_restart_stop: waiting.restart_stop,
            worktree_setup_held: held,
            workspace_retry_stopped: waiting.retry_stopped,
            outside,
            deferred_start: self
                .rewinds()
                .get(command.thread_id())
                .filter(|rewind| rewind.selected)
                .map(|rewind| rewind.run_id.clone()),
        };
        self.env
            .store
            .transact(move |tx| {
                if let Some(receipt) = reads::receipt(tx.conn(), command.command_id())? {
                    return Ok(Written::Seen(receipt));
                }
                let stopping = transient.pending_restart_stop.is_some();
                let now = env.clock.now();
                let plan = {
                    let view = View::new(tx.conn());
                    let context = context::build(&view, &command, &options, transient)?;
                    let decision = Decision {
                        view: &view,
                        facts: &facts,
                        context: &context,
                        now,
                        ids: env.ids.as_ref(),
                    };
                    decide::decide(&command, &decision)?
                };
                if plan.events.is_empty() && !stopping && !may_change_nothing(&command) {
                    return Err(Error::Dispatch {
                        command_id: command.command_id().clone(),
                        command_type: command.type_name(),
                        cause: Some("Command produced no domain events.".to_owned()),
                    });
                }
                if plan.events.is_empty() && plan.effects.is_empty() {
                    // Still recorded, so that a replay does not act on what appeared since.
                    let (receipt, inserted) = tx.accept_unchanged(
                        command.command_id(),
                        command.thread_id(),
                        &command.type_name(),
                        now,
                    )?;
                    if !inserted {
                        return Ok(Written::Seen(receipt));
                    }
                    return Ok(Written::Accepted(DispatchResult {
                        sequence: receipt.result_sequence,
                        stored_events: Vec::new(),
                        replayed: false,
                    }));
                }
                let accepted_at = plan.events.last().map_or(now, DomainEvent::occurred_at);
                let committed = tx.commit(Commit {
                    command_id: command.command_id().clone(),
                    thread_id: command.thread_id().clone(),
                    command_type: command.type_name(),
                    accepted_at,
                    plan,
                })?;
                if !committed.committed {
                    return Ok(Written::Seen(committed.receipt));
                }
                Ok(Written::Accepted(DispatchResult {
                    sequence: committed.receipt.result_sequence,
                    stored_events: committed.events,
                    replayed: false,
                }))
            })
            .await
    }

    /// Records a refusal under the command id, so that a retry gets the same answer. Refusals
    /// that depend on a mode or an open question the user can change are not recorded, nor is a
    /// steer follow-up: the accepted steer drives recovery until one commits.
    async fn reject(&self, command: &Command, error: Error) -> Error {
        let follows_up = matches!(client(command), Some(Client::MessageDispatch(message))
            if message.steer_follow_up_of_run_id.is_some());
        if follows_up
            || matches!(
                error,
                Error::ThreadAboveModeLimit { .. } | Error::SteerBlockedByQuestion { .. }
            )
        {
            return error;
        }
        let rejection = Rejection {
            command_id: command.command_id().clone(),
            thread_id: command.thread_id().clone(),
            command_type: command.type_name(),
            rejected_at: self.env.clock.now(),
            error: error.receipt_message(),
        };
        let receipt = match self
            .env
            .store
            .transact(move |tx| tx.reject(rejection))
            .await
        {
            Ok(receipt) => receipt,
            Err(failed) => return failed,
        };
        // Intake releases the files it claimed on a confirmed rejection only.
        match error {
            Error::Dispatch {
                command_id,
                command_type,
                cause,
            } if receipt.status == ReceiptStatus::Rejected && may_claim_files(command) => {
                Error::CommandRejected {
                    command_id,
                    command_type,
                    cause,
                }
            }
            error => error,
        }
    }

    async fn replay(
        &self,
        command: &Command,
        receipt: CommandReceipt,
    ) -> Result<DispatchResult, Error> {
        if receipt.status == ReceiptStatus::Rejected {
            return Err(Error::CommandPreviouslyRejected {
                command_id: command.command_id().clone(),
                command_type: command.type_name(),
                detail: receipt
                    .error
                    .unwrap_or_else(|| "Previously rejected.".to_owned()),
            });
        }
        match &receipt.thread_id {
            Some(thread_id) if thread_id != command.thread_id() => {
                return Err(Error::CommandIdConflict {
                    command_id: command.command_id().clone(),
                    command_type: command.type_name(),
                    receipt_thread_id: thread_id.clone(),
                    command_thread_id: command.thread_id().clone(),
                });
            }
            Some(_) => {}
            None => {
                return Err(Error::Dispatch {
                    command_id: command.command_id().clone(),
                    command_type: command.type_name(),
                    cause: Some("Conflicting receipt is not a thread command receipt.".to_owned()),
                });
            }
        }
        let command_id = command.command_id().clone();
        let stored_events = self
            .env
            .store
            .read(move |conn| reads::events_by_command(conn, &command_id))
            .await?;
        if let Some(why) = releases_queue(command) {
            self.start_queued_locked(command.thread_id(), why).await?;
        }
        if let Some(Client::MessageDispatch(message)) = client(command)
            && message.usage_limit_continuation_of_run_id.is_some()
            && let Err(error) = self.renew_refused_continuation(message).await
        {
            tracing::warn!(thread = %command.thread_id(), %error, "a usage-limit recovery was not renewed");
        }
        Ok(DispatchResult {
            sequence: receipt.result_sequence,
            stored_events,
            replayed: true,
        })
    }

    /// What a committed command sets going, still under its locks.
    async fn after_commit(&self, command: &Command, result: &DispatchResult) -> Result<(), Error> {
        let thread_id = command.thread_id();
        // Before the thread lock is released: a Stop revokes waiting retries, and a move drops
        // the launch failure of the workspace it left.
        if matches!(client(command), Some(Client::ThreadStop(_))) {
            self.rewinds().remove(thread_id);
            if let Some(setups) = self.state.setups.get() {
                setups.stop_workspace_retries(thread_id);
            }
        }
        if matches!(
            server(command),
            Some(ServerCommand::ThreadWorkspaceMove { .. })
        ) && let Some(setups) = self.state.setups.get()
        {
            setups.clear_workspace_failure(thread_id);
        }
        for event in &result.stored_events {
            if let DomainEvent::TurnItemUpdated(event) = &event.event
                && event.payload.item_type() == "run_interrupt_request"
                && let Some(run_id) = event.payload.item_run_id()
                && matches!(
                    client(command),
                    Some(Client::ThreadStop(_) | Client::RunInterrupt(_))
                )
            {
                self.end_restart_load(&event.thread_id, run_id).await?;
                break;
            }
        }
        if let Some(why) = releases_queue(command) {
            self.start_queued_locked(thread_id, why).await?;
        }
        let claimed = result.stored_events.iter().any(|event| {
            matches!(&event.event, DomainEvent::SubagentUpdated(event)
                if event.payload.completion_delivery.as_ref()
                    .is_some_and(|delivery| delivery.state.as_str() == "claimed"))
        });
        let offers_self = match client(command) {
            Some(Client::NotificationDeliveryAccept(_)) => true,
            Some(
                Client::MessageDispatch(_)
                | Client::QueuedRunCancel(_)
                | Client::RunInterrupt(_)
                | Client::QueuedMessagePromoteToSteer(_),
            ) => claimed,
            _ => false,
        };
        if offers_self {
            self.offer_completions(thread_id).await?;
        }
        let offers_parent = match (client(command), server(command)) {
            (Some(Client::DelegatedTaskWakePolicy(_)), _) => true,
            (Some(Client::DelegatedTaskCompletionDeliveryAcknowledge(acknowledge)), _) => {
                acknowledge.observed_by_run_id.is_none()
            }
            (_, Some(ServerCommand::DelegatedTaskRemoteComplete { .. })) => claimed,
            _ => false,
        };
        if offers_parent {
            self.offer_completions(thread_id).await?;
        }
        let follows_up = matches!(client(command), Some(Client::MessageDispatch(message))
            if message.steer_follow_up_of_run_id.is_some())
            || matches!(server(command), Some(ServerCommand::ThreadHandoffUpdate { expected, handoff, .. })
            if expected.as_deref() == Some("pending")
                && handoff.as_deref().is_none_or(|handoff| {
                    decide::handoff::state_name(Some(handoff)) == Some("failed")
                }));
        if follows_up {
            let why = StartQueued {
                latest_run_ended: true,
                ..StartQueued::default()
            };
            self.start_queued_locked(thread_id, why).await?;
        }
        // A watch that ended or changed can release a wake that waited for it.
        let watches = matches!(
            client(command),
            Some(Client::ThreadPullRequestWatch(_) | Client::ThreadPullRequestUnlink(_))
        ) || matches!(
            server(command),
            Some(ServerCommand::ThreadPullRequestWatchSync { .. })
        );
        if watches {
            let why = StartQueued {
                latest_run_ended: true,
                ..StartQueued::default()
            };
            let started = async {
                self.requeue_locked(thread_id, None).await?;
                self.start_queued_locked(thread_id, why).await
            };
            if let Err(error) = started.await {
                tracing::warn!(thread = %thread_id, %error, "queue not started after a watch changed");
            }
        }
        Ok(())
    }

    async fn end_restart_load(&self, thread_id: &ThreadId, run_id: &RunId) -> Result<(), Error> {
        let (thread, run) = (thread_id.clone(), run_id.clone());
        let session_id = self
            .env
            .store
            .read(move |conn| {
                let view = View::new(conn);
                let Some(run) = view.run(&thread, &run)? else {
                    return Ok(None);
                };
                Ok(view
                    .provider_threads(&thread)?
                    .iter()
                    .find(|candidate| Some(&candidate.id) == run.provider_thread_id.as_ref())
                    .and_then(|candidate| candidate.provider_session_id.clone()))
            })
            .await?;
        if let Some(session_id) = session_id
            && let Some(session) = self.sessions.get(&session_id, thread_id).await
        {
            session.end_restart_load(run_id.clone()).await;
        }
        Ok(())
    }

    async fn offer_completions(&self, parent_thread_id: &ThreadId) -> Result<(), Error> {
        match self
            .state
            .completions
            .get()
            .and_then(std::sync::Weak::upgrade)
        {
            Some(completions) => completions.offer(parent_thread_id).await,
            None => Ok(()),
        }
    }
}

/// A command that releases the held queue starts it once it is stored.
fn releases_queue(command: &Command) -> Option<StartQueued> {
    let queued_run_id = match client(command)? {
        Client::QueueResume(_) => None,
        Client::QueuedRunStart(start) => Some(start.run_id.clone()),
        _ => return None,
    };
    Some(StartQueued {
        latest_run_ended: false,
        user_started: true,
        queued_run_id,
    })
}

/// Commands that may find nothing to do and are accepted all the same. The reactions are among
/// them: each looks again at what it reacts to, and some only queue an effect.
fn may_change_nothing(command: &Command) -> bool {
    match (client(command), server(command)) {
        // A stale visit changes no read state; a launch claims its command id with the group.
        (Some(command), _) => match command {
            Client::ThreadVisit(_)
            | Client::ThreadPullRequestWatch(_)
            | Client::ThreadStop(_)
            | Client::SubagentStop(_)
            | Client::QueuedRunReorder(_)
            | Client::ThreadGroupSet(_) => true,
            Client::DelegatedTaskCompletionDeliveryAcknowledge(command) => {
                command.observed_by_run_id.is_none()
            }
            Client::ThreadDelete(command) => command.only_if_unused == Some(true),
            _ => false,
        },
        (_, Some(command)) => matches!(
            command,
            ServerCommand::ThreadBackgroundWorkSettle { .. }
                | ServerCommand::ThreadPullRequestWatchChecksReopen { .. }
                | ServerCommand::ThreadInterruptUnresponsive { .. }
                | ServerCommand::DelegatedTaskFinalize { .. }
                | ServerCommand::DelegatedTaskDeliverySettle { .. }
                | ServerCommand::DelegatedTaskDeliveryReopen { .. }
                | ServerCommand::DelegatedTaskSessionsRelease { .. }
                | ServerCommand::ThreadHoldsRelease { .. }
                | ServerCommand::RestartContinuationRetry { .. }
                | ServerCommand::InterruptIfRunning(_)
        ),
        _ => false,
    }
}

fn may_claim_files(command: &Command) -> bool {
    match client(command) {
        Some(Client::QueuedRunEdit(_)) => true,
        Some(Client::MessageDispatch(message)) => !message.attachments.is_empty(),
        Some(Client::RuntimeRequestRespond(respond)) => respond
            .attachments_by_question_id
            .as_ref()
            .is_some_and(|files| files.values().any(|files| !files.is_empty())),
        _ => false,
    }
}
