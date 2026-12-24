//! The effect `provider-thread.rollback` (`CheckpointRollbackService.ts`): rewind the native
//! conversation to a checkpoint, restore the files when asked, and mark what came after as
//! rolled back.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};
use vanish_contracts::{
    CheckpointId, CheckpointScopeId, NodeId, OrchestrationV2AppThread, OrchestrationV2Checkpoint,
    OrchestrationV2CheckpointScope, OrchestrationV2ContextHandoff, OrchestrationV2ExecutionNode,
    OrchestrationV2PlanArtifact, OrchestrationV2ProviderSession, OrchestrationV2ProviderThread,
    OrchestrationV2ProviderTurn, OrchestrationV2Run, ProviderThreadId, RunId, ThreadId,
};
use vanish_db::rusqlite::Connection;
use vanish_git::checkpoint::{CaptureInput, RestoreInput};

use super::checkpoint::{nested_paths, ordinal_ref, record, scope_ref};
use super::delivery::{native_thread_id, wire};
use super::isolation::{SHARED_WORKSPACE_RESTORE_MESSAGE, restore_isolated};
use super::{Effects, Failure};
use crate::decide::thread_state::provider_turn_for_run;
use crate::model::{DomainEvent, Effect, Error, EventBody, OpenSession, RollbackTarget, Write};
use crate::store::reads;

pub(super) const ROLLBACK_FAILED: &str = "The provider could not roll back this conversation. Try again; if it keeps failing, check the provider and server logs.";
const INDEX_LOCKED: &str =
    "Git's index is locked. Wait for other Git operations to finish, then try again.";
/// A little under the effect's own limit, so that a hanging rewind is still reported.
const LIMIT: Duration = Duration::from_secs(14 * 60);

/// What a rewind is asked to do.
#[derive(Debug, Clone)]
pub(super) struct Rewind {
    pub provider_thread_id: ProviderThreadId,
    pub checkpoint_id: CheckpointId,
    pub scope_id: CheckpointScopeId,
    pub restore_files: bool,
}

/// The records a rewind works from, read at once.
struct Context {
    thread: OrchestrationV2AppThread,
    provider_thread: OrchestrationV2ProviderThread,
    checkpoint: OrchestrationV2Checkpoint,
    scope: OrchestrationV2CheckpointScope,
    has_active_run: bool,
    target_ordinal: u64,
    /// The handoff of a failed first run that the rewind returns to.
    rewind_handoff: Option<OrchestrationV2ContextHandoff>,
    target_turn: Option<OrchestrationV2ProviderTurn>,
    provider_turns: Vec<OrchestrationV2ProviderTurn>,
    runs_to_rollback: Vec<OrchestrationV2Run>,
    root_nodes: Vec<OrchestrationV2ExecutionNode>,
    stale: Vec<OrchestrationV2Checkpoint>,
    discarded_handoffs: Vec<OrchestrationV2ContextHandoff>,
    discarded_plans: Vec<OrchestrationV2PlanArtifact>,
    rolled_back_attempts: HashSet<vanish_contracts::RunAttemptId>,
    session: Option<OrchestrationV2ProviderSession>,
}

enum Loaded {
    Deleted,
    Invalid,
    ProviderChanged,
    Ready(Box<Context>),
}

fn intermediate_baseline(checkpoint: &OrchestrationV2Checkpoint) -> bool {
    checkpoint.app_run_ordinal.is_none()
        && checkpoint.run_id.is_none()
        && checkpoint.ordinal_within_scope > 0
}

fn invalid_target(thread_id: &ThreadId, rewind: &Rewind) -> Failure {
    Failure::Execution(format!(
        "Rollback target {} for provider thread {} on thread {thread_id} is incomplete or invalid.",
        rewind.checkpoint_id, rewind.provider_thread_id
    ))
}

fn provider_changed(thread_id: &ThreadId, rewind: &Rewind) -> Failure {
    Failure::Execution(format!(
        "Active provider changed before rollback target {} could execute on thread {thread_id}.",
        rewind.checkpoint_id
    ))
}

fn shared_workspace() -> Failure {
    Failure::Execution(SHARED_WORKSPACE_RESTORE_MESSAGE.to_owned())
}

/// The message clients see. Only a held Git index lock gets its own explanation.
fn client_message(failure: &Failure) -> &'static str {
    let text = failure.describe();
    if text.contains("index.lock") || text.contains(INDEX_LOCKED) {
        INDEX_LOCKED
    } else {
        ROLLBACK_FAILED
    }
}

/// The checkpoint a file rewind to run `target` restores a tracked repository to
/// (`repositoryRewindCheckpoint`). Its records are sparse: the first snapshot at or after the
/// target is the target's own, or the baseline before the first later run that changed it.
fn repository_target<'a>(
    checkpoints: &[&'a OrchestrationV2Checkpoint],
    target: u64,
) -> Option<&'a OrchestrationV2Checkpoint> {
    let first = checkpoints
        .iter()
        .filter(|checkpoint| {
            wire(&checkpoint.status) == "ready" && checkpoint.ordinal_within_scope >= target
        })
        .min_by_key(|checkpoint| checkpoint.ordinal_within_scope)?;
    // A later run's own checkpoint holds that run's changes, not the state before them.
    if first.ordinal_within_scope != target && first.run_id.is_some() {
        return None;
    }
    // A run whose snapshot failed in between may have changed the repository unrecorded.
    let unrecorded = checkpoints.iter().any(|checkpoint| {
        checkpoint.run_id.is_some()
            && matches!(wire(&checkpoint.status).as_str(), "error" | "missing")
            && checkpoint.ordinal_within_scope > target
            && checkpoint.ordinal_within_scope < first.ordinal_within_scope
    });
    (!unrecorded).then_some(*first)
}

/// The full-thread handoff a failed first run left for the thread that replaced it
/// (`findProviderHandoffAtRewindBoundary`).
fn handoff_at_boundary(
    provider_thread: &OrchestrationV2ProviderThread,
    predecessor: &OrchestrationV2Run,
    handoff: OrchestrationV2ContextHandoff,
) -> Option<OrchestrationV2ContextHandoff> {
    let source = predecessor.provider_thread_id.as_ref()?;
    let matches = wire(&predecessor.status) == "failed"
        && predecessor.checkpoint_id.is_none()
        && source != &provider_thread.id
        && provider_thread.first_run_ordinal == Some(predecessor.ordinal + 1)
        && handoff.to_provider_thread_id == provider_thread.id
        && handoff.from_provider_thread_ids.contains(source)
        && handoff.covered_run_ordinals.to == predecessor.ordinal
        && wire(&handoff.strategy) == "full_thread_summary"
        && wire(&handoff.status) == "ready";
    matches.then_some(handoff)
}

fn plan_parts(plan: &OrchestrationV2PlanArtifact) -> (String, Option<&RunId>, &NodeId) {
    match plan {
        OrchestrationV2PlanArtifact::ProposedPlan(plan) => {
            (wire(&plan.status), plan.run_id.as_ref(), &plan.node_id)
        }
        OrchestrationV2PlanArtifact::TodoList(plan) => {
            (wire(&plan.status), plan.run_id.as_ref(), &plan.node_id)
        }
    }
}

fn superseded(plan: &OrchestrationV2PlanArtifact) -> Result<OrchestrationV2PlanArtifact, Error> {
    let mut plan = plan.clone();
    match &mut plan {
        OrchestrationV2PlanArtifact::ProposedPlan(plan) => {
            plan.status = record(Value::from("superseded"))?;
        }
        OrchestrationV2PlanArtifact::TodoList(plan) => {
            plan.status = record(Value::from("superseded"))?;
        }
    }
    Ok(plan)
}

fn load(conn: &Connection, thread_id: &ThreadId, rewind: &Rewind) -> Result<Loaded, Error> {
    let Some(thread) = reads::thread(conn, thread_id)? else {
        return Ok(Loaded::Invalid);
    };
    if thread.deleted_at.is_some() {
        return Ok(Loaded::Deleted);
    }
    let provider_thread = reads::provider_threads(conn, thread_id)?
        .into_iter()
        .find(|found| found.id == rewind.provider_thread_id);
    let checkpoint = reads::checkpoint(conn, &rewind.checkpoint_id)?
        .filter(|checkpoint| &checkpoint.thread_id == thread_id);
    let scopes = reads::checkpoint_scopes(conn, thread_id)?;
    let scope = scopes
        .iter()
        .find(|scope| scope.id == rewind.scope_id)
        .cloned();
    let (Some(provider_thread), Some(checkpoint), Some(scope)) =
        (provider_thread, checkpoint, scope)
    else {
        return Ok(Loaded::Invalid);
    };
    // A repository's checkpoints follow the thread's; they are not a place to rewind to.
    if provider_thread.provider_session_id.is_none()
        || scope.repository_path.is_some()
        || checkpoint.scope_id != scope.id
        || wire(&checkpoint.status) == "stale"
    {
        return Ok(Loaded::Invalid);
    }
    if thread.active_provider_thread_id.as_ref() != Some(&provider_thread.id)
        || provider_thread.provider_instance_id != thread.model_selection.instance_id
    {
        return Ok(Loaded::ProviderChanged);
    }
    let target_ordinal = checkpoint
        .app_run_ordinal
        .unwrap_or(checkpoint.ordinal_within_scope);
    let runs = reads::runs(conn, thread_id)?;
    let handoffs = reads::context_handoffs(conn, thread_id)?;
    let attempts = reads::run_attempts(conn, thread_id)?;
    let turns = reads::provider_turns(conn, thread_id)?;
    let rewind_handoff = (wire(&scope.kind) == "root_run" && intermediate_baseline(&checkpoint))
        .then(|| {
            let source = runs.iter().find(|run| run.ordinal == target_ordinal)?;
            let destination = runs.iter().find(|run| run.ordinal == target_ordinal + 1)?;
            if destination.root_node_id.as_ref() != Some(&checkpoint.node_id) {
                return None;
            }
            let handoff = handoffs
                .iter()
                .find(|handoff| Some(&handoff.id) == destination.context_handoff_id.as_ref())?;
            handoff_at_boundary(&provider_thread, source, handoff.clone())
        })
        .flatten();
    let target_run = runs
        .iter()
        .find(|run| run.ordinal == target_ordinal && wire(&run.status) != "rolled_back");
    let target_turn =
        target_run.and_then(|run| provider_turn_for_run(&turns, &attempts, run).cloned());
    let runs_to_rollback: Vec<OrchestrationV2Run> = runs
        .iter()
        .filter(|run| {
            run.ordinal > target_ordinal
                && matches!(
                    wire(&run.status).as_str(),
                    "completed" | "interrupted" | "failed" | "cancelled"
                )
        })
        .cloned()
        .collect();
    let rolled: HashSet<&RunId> = runs_to_rollback.iter().map(|run| &run.id).collect();
    let mut root_nodes = Vec::new();
    for run in &runs_to_rollback {
        if let Some(id) = &run.root_node_id
            && let Some(node) = reads::node(conn, id)?
        {
            root_nodes.push(node);
        }
    }
    let manual: HashSet<&CheckpointScopeId> = scopes
        .iter()
        .filter(|scope| wire(&scope.kind) == "manual")
        .map(|scope| &scope.id)
        .collect();
    let mut stale: Vec<OrchestrationV2Checkpoint> = reads::checkpoints(conn, thread_id)?
        .into_iter()
        .filter(|found| {
            wire(&found.status) != "stale"
                && ((found.scope_id == scope.id
                    && found.app_run_ordinal.unwrap_or(found.ordinal_within_scope)
                        > target_ordinal)
                    || (found.ordinal_within_scope > target_ordinal
                        && manual.contains(&found.scope_id)))
        })
        .collect();
    stale.sort_by_key(|found| {
        (
            found.scope_id != scope.id,
            found.scope_id.to_string(),
            found.ordinal_within_scope,
        )
    });
    let discarded_handoffs = handoffs
        .into_iter()
        .filter(|handoff| {
            let Some(delivery) = &handoff.delivery else {
                return false;
            };
            handoff.to_provider_thread_id == provider_thread.id
                && wire(&delivery.status) == "inline"
                && match &delivery.run_id {
                    Some(run_id) => rolled.contains(run_id),
                    None => rolled.contains(&handoff.target_run_id),
                }
        })
        .collect();
    let discarded_plans = reads::plans(conn, thread_id)?
        .into_iter()
        .filter(|plan| {
            let (status, run_id, _) = plan_parts(plan);
            status != "superseded" && run_id.is_some_and(|id| rolled.contains(id))
        })
        .collect();
    let rolled_back_attempts = attempts
        .iter()
        .filter(|attempt| {
            runs.iter()
                .any(|run| run.id == attempt.run_id && wire(&run.status) == "rolled_back")
        })
        .map(|attempt| attempt.id.clone())
        .collect();
    let session = reads::provider_sessions(conn, thread_id)?
        .into_iter()
        .find(|session| Some(&session.id) == provider_thread.provider_session_id.as_ref());
    Ok(Loaded::Ready(Box::new(Context {
        has_active_run: runs
            .iter()
            .any(|run| matches!(wire(&run.status).as_str(), "running" | "waiting")),
        target_ordinal,
        rewind_handoff,
        target_turn,
        provider_turns: turns,
        runs_to_rollback,
        root_nodes,
        stale,
        discarded_handoffs,
        discarded_plans,
        rolled_back_attempts,
        session,
        thread,
        provider_thread,
        checkpoint,
        scope,
    })))
}

/// A leftover folder moved out of the way of a new checkout. Unless the new one is kept, the
/// folder goes back.
struct SetAside {
    worktree: PathBuf,
    aside: PathBuf,
    armed: bool,
}

impl SetAside {
    fn take(worktree: &Path, name: &str) -> std::io::Result<Self> {
        let parent = worktree.parent().unwrap_or(worktree);
        let aside = parent.join(format!(".vanish-replaced-{name}"));
        std::fs::create_dir(&aside)?;
        if let Err(error) = std::fs::rename(worktree, aside.join("folder")) {
            let _ = std::fs::remove_dir(&aside);
            return Err(error);
        }
        Ok(Self {
            worktree: worktree.to_path_buf(),
            aside,
            armed: true,
        })
    }

    /// Keeps the new checkout and moves over what it does not have, so that ignored files such
    /// as `.env.local` survive as in any file rewind.
    fn keep(mut self) {
        self.armed = false;
        let moved = move_missing(&self.aside.join("folder"), &self.worktree)
            .and_then(|()| std::fs::remove_dir_all(&self.aside));
        if let Err(error) = moved {
            tracing::warn!(%error, aside = %self.aside.display(), "Edit from here left a worktree folder set aside");
        }
    }
}

impl Drop for SetAside {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let restored = std::fs::remove_dir_all(&self.worktree)
            .or_else(|error| match error.kind() {
                std::io::ErrorKind::NotFound => Ok(()),
                _ => Err(error),
            })
            .and_then(|()| std::fs::rename(self.aside.join("folder"), &self.worktree))
            .and_then(|()| std::fs::remove_dir_all(&self.aside));
        if let Err(error) = restored {
            tracing::warn!(%error, aside = %self.aside.display(), "Edit from here left a worktree folder set aside");
        }
    }
}

/// Merges `from` into `to` by renaming; an entry `to` already has stays as it is there.
fn move_missing(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut pending = vec![(from.to_path_buf(), to.to_path_buf())];
    while let Some((from, to)) = pending.pop() {
        for entry in std::fs::read_dir(&from)? {
            let entry = entry?;
            let (source, target) = (entry.path(), to.join(entry.file_name()));
            match std::fs::symlink_metadata(&target) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    std::fs::rename(&source, &target)?;
                }
                Err(error) => return Err(error),
                Ok(found) => {
                    if found.is_dir() && entry.file_type()?.is_dir() {
                        pending.push((source, target));
                    }
                }
            }
        }
    }
    Ok(())
}

impl Effects {
    pub(super) async fn rollback(
        &self,
        effect: &Effect,
        rewind: Rewind,
        will_retry: bool,
    ) -> Result<(), Failure> {
        let outcome = tokio::time::timeout(LIMIT, self.rewind(effect, &rewind))
            .await
            .unwrap_or(Err(Failure::TimedOut(LIMIT)));
        if let Err(failure) = &outcome
            && !will_retry
        {
            let reported = self
                .dispatch(json!({
                    "type": "checkpoint.rollback.fail",
                    "commandId": format!("{}:rollback-failed", effect.command_id),
                    "threadId": effect.thread_id,
                    "requestId": effect.command_id,
                    "message": client_message(failure),
                }))
                .await;
            if let Err(error) = reported {
                tracing::warn!(effect_id = %effect.id, %error, "Failed to record rollback failure");
            }
        }
        outcome
    }

    async fn context(&self, thread_id: &ThreadId, rewind: &Rewind) -> Result<Loaded, Error> {
        let (thread_id, rewind) = (thread_id.clone(), rewind.clone());
        self.inner
            .env
            .store
            .read(move |conn| load(conn, &thread_id, &rewind))
            .await
    }

    async fn rewind(&self, effect: &Effect, rewind: &Rewind) -> Result<(), Failure> {
        let thread_id = &effect.thread_id;
        let id = thread_id.clone();
        let worktree = self
            .inner
            .env
            .store
            .read(move |conn| Ok(reads::thread(conn, &id)?.and_then(|thread| thread.worktree_path)))
            .await?;
        // Storage cleanup removes worktrees under the same lease, and turn starts wait while
        // files are restored.
        let worktree = worktree.map(|path| {
            std::path::absolute(&path).map_or(path, |path| path.to_string_lossy().into_owned())
        });
        let _lease = match &worktree {
            Some(path) => Some(
                self.inner
                    .host
                    .lease_rollback(path, rewind.restore_files)
                    .await,
            ),
            None => None,
        };
        let context = match self.context(thread_id, rewind).await? {
            Loaded::Deleted => return Ok(()),
            Loaded::Invalid => return Err(invalid_target(thread_id, rewind)),
            Loaded::ProviderChanged => return Err(provider_changed(thread_id, rewind)),
            Loaded::Ready(context) => context,
        };
        if context.has_active_run {
            return Err(invalid_target(thread_id, rewind));
        }
        let restore_files = rewind.restore_files;
        let checkpoint_status = wire(&context.checkpoint.status);
        // Missing or failed snapshots support a conversation rewind. A plain project folder of a
        // task folder is no repository: it has no snapshot, by design.
        let restorable = checkpoint_status == "ready"
            || (!restore_files && matches!(checkpoint_status.as_str(), "error" | "missing"))
            || (checkpoint_status == "missing" && !self.is_repository(&context.scope.cwd).await?);
        if !restorable {
            return Err(invalid_target(thread_id, rewind));
        }
        let intermediate = intermediate_baseline(&context.checkpoint);
        if intermediate
            && (restore_files
                || context
                    .rewind_handoff
                    .as_ref()
                    .and_then(|handoff| handoff.delivery.as_ref())
                    .is_none_or(|delivery| wire(&delivery.status) != "inline"))
        {
            return Err(invalid_target(thread_id, rewind));
        }
        let target = self
            .rollback_target(thread_id, rewind, &context, intermediate)
            .await?;

        let provider_thread = &context.provider_thread;
        let adapter = self
            .inner
            .sessions
            .adapter(&context.thread.model_selection.instance_id);
        let driver = provider_thread
            .native_thread_ref
            .as_ref()
            .map_or(&provider_thread.driver, |native| &native.driver);
        // Recreating a checkout moves files, so a provider that cannot open this thread stops
        // first.
        if adapter.is_none_or(|adapter| adapter.driver() != driver) {
            return Err(Failure::Execution(ROLLBACK_FAILED.to_owned()));
        }
        let set_aside = self.restore_workspace(effect, rewind, &context).await?;
        if restore_files && !self.isolated(&context).await? {
            return Err(shared_workspace());
        }

        // Before the provider conversation changes: a rewind with nothing to restore is refused.
        let repositories = if restore_files {
            let Some(found) = self
                .repository_scopes(&context.scope, &context.thread)
                .await?
            else {
                return Err(Failure::Execution(
                    "The thread's repositories could not be read.".to_owned(),
                ));
            };
            found
        } else {
            Vec::new()
        };
        let recorded = if repositories.is_empty() {
            Vec::new()
        } else {
            let id = thread_id.clone();
            self.inner
                .env
                .store
                .read(move |conn| reads::checkpoints(conn, &id))
                .await?
        };
        let mut restore_targets = Vec::new();
        let mut unrestorable = Vec::new();
        if checkpoint_status == "ready" {
            restore_targets.push((&context.scope, context.checkpoint.clone()));
        }
        for repository in &repositories {
            let own: Vec<&OrchestrationV2Checkpoint> = recorded
                .iter()
                .filter(|checkpoint| checkpoint.scope_id == repository.id)
                .collect();
            if let Some(found) = repository_target(&own, context.target_ordinal) {
                restore_targets.push((repository, found.clone()));
            } else if own.iter().any(|checkpoint| {
                checkpoint.ordinal_within_scope > context.target_ordinal
                    && wire(&checkpoint.status) != "stale"
                    && (wire(&checkpoint.status) == "ready" || checkpoint.run_id.is_some())
            }) {
                // Changed by a discarded run, with no snapshot of how it was before.
                unrestorable.push(repository);
            }
        }
        if !unrestorable.is_empty() {
            tracing::warn!(%thread_id, "Edit from here cannot restore repositories without a snapshot");
        }
        if restore_files && restore_targets.is_empty() {
            return Err(invalid_target(thread_id, rewind));
        }

        let session_id = provider_thread
            .provider_session_id
            .clone()
            .ok_or_else(|| invalid_target(thread_id, rewind))?;
        let project_id = context.thread.project_id.clone();
        let project = self
            .inner
            .env
            .store
            .read(move |conn| reads::project(conn, &project_id))
            .await?;
        let policy = self
            .runtime_policy(
                context.thread.clone(),
                context.thread.model_selection.clone(),
                project,
            )
            .await?;
        let session = self
            .inner
            .sessions
            .open(
                &context.thread.model_selection.instance_id,
                OpenSession {
                    thread_id: thread_id.clone(),
                    provider_session_id: session_id,
                    model_selection: context.thread.model_selection.clone(),
                    runtime_policy: policy,
                    title: Some(context.thread.title.clone()),
                    provider_thread: Some(Box::new(provider_thread.clone())),
                    resume_from_session: context.session.clone().map(Box::new),
                    initial_native_thread_id: native_thread_id(provider_thread),
                    imported_native_session: false,
                    fork_native_session: false,
                    restart_continuation_run_id: None,
                },
            )
            .await?;
        // The restore below resets tracked and untracked files, so what is moved back is what
        // git ignores.
        if let Some(set_aside) = set_aside {
            set_aside.keep();
        }

        // Rolled-back turns stay in history but are no longer in the provider conversation.
        let turns: Vec<OrchestrationV2ProviderTurn> = context
            .provider_turns
            .iter()
            .filter(|turn| {
                turn.provider_thread_id == provider_thread.id
                    && turn
                        .run_attempt_id
                        .as_ref()
                        .is_none_or(|id| !context.rolled_back_attempts.contains(id))
            })
            .cloned()
            .collect();
        // A first prompt stopped before the provider started left nothing to rewind.
        let never_started = native_thread_id(provider_thread).is_none() && turns.is_empty();
        let rewound = if context.runs_to_rollback.is_empty() || never_started {
            provider_thread.clone()
        } else {
            session.session.rollback(target, turns).await?
        };
        if restore_files {
            let scopes: Vec<&OrchestrationV2CheckpointScope> = std::iter::once(&context.scope)
                .chain(&repositories)
                .collect();
            self.restore_files(&restore_targets, &scopes).await?;
        }
        let labels = unrestorable
            .iter()
            .map(|scope| {
                scope.label.clone().unwrap_or_else(|| {
                    Path::new(&scope.cwd).file_name().map_or_else(
                        || scope.cwd.clone(),
                        |name| name.to_string_lossy().into_owned(),
                    )
                })
            })
            .collect();
        let Some(committed) = self.commit_rewind(effect, rewind, rewound, labels).await? else {
            return Ok(());
        };
        // These wait on the folder's lock, which a turn-end capture can hold until its git
        // timeout; still before this effect ends, so the next baseline comes after them.
        self.discard_snapshots(&committed).await;
        Ok(())
    }

    async fn isolated(&self, context: &Context) -> Result<bool, Error> {
        let task_worktrees: Vec<String> = self
            .inner
            .host
            .repository_folders(&context.thread)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|folder| folder.path)
            .collect();
        let (thread, cwd) = (context.thread.clone(), context.scope.cwd.clone());
        self.inner
            .env
            .store
            .read(move |conn| restore_isolated(conn, &thread, &cwd, &task_worktrees))
            .await
    }

    /// Puts back the checkouts cleanup removed. A folder without its checkout is replaced,
    /// which only a file restore does.
    async fn restore_workspace(
        &self,
        effect: &Effect,
        rewind: &Rewind,
        context: &Context,
    ) -> Result<Option<SetAside>, Failure> {
        let thread = &context.thread;
        let (Some(worktree), Some(_)) = (&thread.worktree_path, &thread.branch) else {
            return Ok(None);
        };
        let path = Path::new(worktree);
        let leftover = rewind.restore_files
            && tokio::fs::try_exists(path).await.unwrap_or(false)
            && !tokio::fs::try_exists(path.join(".git"))
                .await
                .unwrap_or(true)
            && self.inner.host.is_managed_worktree(worktree);
        let mut set_aside = None;
        if leftover {
            if !self.isolated(context).await? {
                return Err(shared_workspace());
            }
            let name = scope_ref(&context.scope.id, &effect.id);
            let name = name.rsplit('/').next().unwrap_or("leftover");
            let name: String = name
                .chars()
                .filter(char::is_ascii_alphanumeric)
                .take(16)
                .collect();
            set_aside = Some(SetAside::take(path, &name).map_err(|error| {
                Failure::Execution(format!("Could not set the worktree folder aside: {error}"))
            })?);
        }
        if let Err(failure) = self.inner.host.prepare_workspace(thread, false).await {
            return Err(Failure::Execution(failure.message));
        }
        Ok(set_aside)
    }

    async fn rollback_target(
        &self,
        thread_id: &ThreadId,
        rewind: &Rewind,
        context: &Context,
        intermediate: bool,
    ) -> Result<RollbackTarget, Failure> {
        let checkpoint_id = context.checkpoint.id.clone();
        if context.target_ordinal == 0 || intermediate {
            return Ok(RollbackTarget::ThreadStart { checkpoint_id });
        }
        let Some(turn) = context
            .target_turn
            .clone()
            .filter(|turn| turn.provider_thread_id == context.provider_thread.id)
        else {
            return Err(Failure::Execution(format!(
                "Provider turn for rollback target {} is unavailable on provider thread {}.",
                rewind.checkpoint_id, rewind.provider_thread_id
            )));
        };
        let (thread_id, attempt_id) = (thread_id.clone(), turn.run_attempt_id.clone());
        let message = self
            .inner
            .env
            .store
            .read(move |conn| {
                let attempts = reads::run_attempts(conn, &thread_id)?;
                let Some(attempt) = attempts
                    .iter()
                    .find(|found| Some(&found.id) == attempt_id.as_ref())
                else {
                    return Ok(None);
                };
                match reads::run(conn, &attempt.run_id)? {
                    Some(run) => reads::message(conn, &run.user_message_id),
                    None => Ok(None),
                }
            })
            .await?;
        Ok(RollbackTarget::ProviderTurn {
            checkpoint_id,
            app_run_ordinal: context.target_ordinal,
            provider_turn: Box::new(turn),
            message: message.map(Box::new),
        })
    }

    /// Restores every target, or puts back how the folders were.
    async fn restore_files(
        &self,
        targets: &[(&OrchestrationV2CheckpointScope, OrchestrationV2Checkpoint)],
        scopes: &[&OrchestrationV2CheckpointScope],
    ) -> Result<(), Failure> {
        for (scope, checkpoint) in targets {
            let status = wire(&checkpoint.status);
            if status != "ready" {
                return Err(Failure::Execution(format!(
                    "Checkpoint status is {status}."
                )));
            }
            let cwd = Path::new(&scope.cwd);
            if !self
                .inner
                .checkpoints
                .has_ref(cwd, checkpoint.r#ref.as_ref())
                .await?
            {
                return Err(Failure::Execution(
                    "Checkpoint ref is unavailable.".to_owned(),
                ));
            }
        }
        let nested = nested_paths(scopes).await;
        let mut snapshots: Vec<(PathBuf, String, Vec<String>)> = Vec::new();
        let mut result = Ok(());
        for (scope, checkpoint) in targets {
            let excluded = nested.get(&scope.id).cloned().unwrap_or_default();
            result = self
                .restore_one(scope, checkpoint, excluded, &mut snapshots)
                .await;
            if result.is_err() {
                break;
            }
        }
        // A snapshot that could not be put back is the only copy of the folder before the rewind.
        let mut unrecovered: HashSet<PathBuf> = HashSet::new();
        if result.is_err() {
            for (cwd, reference, excluded) in snapshots.iter().rev() {
                let _lock = self.inner.folders.lock(&cwd.to_string_lossy()).await;
                let restored = self
                    .inner
                    .checkpoints
                    .restore(RestoreInput {
                        cwd: cwd.clone(),
                        checkpoint_ref: reference.clone(),
                        fallback_to_head: false,
                        exclude_paths: excluded.clone(),
                    })
                    .await;
                if !matches!(restored, Ok(true)) {
                    unrecovered.insert(cwd.clone());
                    tracing::warn!(cwd = %cwd.display(), reference, "A failed rewind left a folder partly restored");
                }
            }
        }
        for (cwd, reference, _) in &snapshots {
            if unrecovered.contains(cwd) {
                continue;
            }
            let _lock = self.inner.folders.lock(&cwd.to_string_lossy()).await;
            let deleted = self
                .inner
                .checkpoints
                .delete_refs(cwd, std::slice::from_ref(reference))
                .await;
            if let Err(error) = deleted {
                tracing::debug!(%error, "Kept a pre-rewind snapshot");
            }
        }
        result
    }

    async fn restore_one(
        &self,
        scope: &OrchestrationV2CheckpointScope,
        checkpoint: &OrchestrationV2Checkpoint,
        excluded: Vec<String>,
        snapshots: &mut Vec<(PathBuf, String, Vec<String>)>,
    ) -> Result<(), Failure> {
        let _lock = self.inner.folders.lock(&scope.cwd).await;
        // Git restores populated submodules too, even without a target of their own.
        self.inner.folders.stop_preparing(&scope.cwd);
        let cwd = PathBuf::from(&scope.cwd);
        let before = scope_ref(&scope.id, "pre-rewind");
        // One an earlier failed rewind left is still the only copy of how the folder was.
        if !self.inner.checkpoints.has_ref(&cwd, &before).await? {
            let input = CaptureInput {
                cwd: cwd.clone(),
                checkpoint_ref: before.clone(),
                previous_checkpoint_ref: None,
                exclude_paths: excluded.clone(),
            };
            self.inner.checkpoints.capture(input, None).await?;
        }
        snapshots.push((cwd.clone(), before, excluded.clone()));
        // What this process knew of the folder no longer holds.
        self.inner.folders.forget_repository(&scope.id);
        let restored = self
            .inner
            .checkpoints
            .restore(RestoreInput {
                cwd,
                checkpoint_ref: checkpoint.r#ref.to_string(),
                fallback_to_head: false,
                exclude_paths: excluded,
            })
            .await?;
        if restored {
            Ok(())
        } else {
            Err(Failure::Execution(
                "Checkpoint ref is unavailable.".to_owned(),
            ))
        }
    }

    /// Marks what came after the target as rolled back. `None`: the thread was deleted meanwhile.
    async fn commit_rewind(
        &self,
        effect: &Effect,
        rewind: &Rewind,
        rewound: OrchestrationV2ProviderThread,
        unrestored: Vec<String>,
    ) -> Result<Option<Box<Context>>, Failure> {
        let effects = self.clone();
        let (thread_id, request_id, rewind_) = (
            effect.thread_id.clone(),
            effect.command_id.clone(),
            rewind.clone(),
        );
        self.inner.sessions.barrier(&thread_id).await;
        let committed = self
            .inner
            .env
            .store
            .transact(move |tx| {
                let context = match load(tx.conn(), &thread_id, &rewind_)? {
                    Loaded::Deleted => return Ok(Some(None)),
                    Loaded::Invalid | Loaded::ProviderChanged => return Ok(None),
                    Loaded::Ready(context) => context,
                };
                let events = effects.rewind_events(&context, rewound, &request_id, unrestored)?;
                tx.write(Write {
                    events,
                    ..Write::default()
                })?;
                Ok(Some(Some(context)))
            })
            .await?;
        committed.ok_or_else(|| provider_changed(&effect.thread_id, rewind))
    }

    fn rewind_events(
        &self,
        context: &Context,
        rewound: OrchestrationV2ProviderThread,
        request_id: &vanish_contracts::CommandId,
        unrestored: Vec<String>,
    ) -> Result<Vec<DomainEvent>, Error> {
        let now = self.inner.env.clock.now();
        let thread_id = &context.thread.id;
        let provider_thread = &context.provider_thread;
        let meta = || {
            let mut meta = self.meta(thread_id)?;
            meta.provider_instance_id = Some(provider_thread.provider_instance_id.clone());
            Ok::<_, Error>(meta)
        };
        let mut events = Vec::new();
        // First, so a client that sees the runs rolled back already knows what was left.
        if !unrestored.is_empty() {
            let mut thread = context.thread.clone();
            thread.rollback_unrestored = Some(record(json!({
                "requestId": request_id,
                "repositories": unrestored,
            }))?);
            thread.updated_at = now;
            let mut meta = self.meta(thread_id)?;
            meta.provider_instance_id = Some(context.thread.provider_instance_id.clone());
            events.push(meta.event(EventBody::Thread(
                record(Value::from("thread.metadata-updated"))?,
                Box::new(thread),
            )));
        }
        let mut updated = rewound;
        // A rewind can replace the native session; queued and starting runs point at this row.
        updated.id = provider_thread.id.clone();
        updated.created_at = provider_thread.created_at;
        // Usage measured before the rewind counts discarded turns.
        updated.context_usage = None;
        if intermediate_baseline(&context.checkpoint) {
            updated.first_run_ordinal = provider_thread.first_run_ordinal;
        }
        updated.last_run_ordinal = (context.target_ordinal > 0).then_some(context.target_ordinal);
        updated.updated_at = now;
        let mut thread_meta = meta()?;
        thread_meta.driver = Some(provider_thread.driver.clone());
        events.push(thread_meta.event(EventBody::ProviderThreadUpdated(Box::new(updated))));
        // Inline history was part of a discarded prompt, even if the native session kept its id.
        let mut seen = HashSet::new();
        for handoff in context
            .rewind_handoff
            .iter()
            .chain(&context.discarded_handoffs)
        {
            if !seen.insert(&handoff.id) {
                continue;
            }
            let mut cleared = handoff.clone();
            cleared.delivery = None;
            cleared.to_provider_thread_id = provider_thread.id.clone();
            cleared.updated_at = now;
            events.push(meta()?.event(EventBody::ContextHandoffUpdated(Box::new(cleared))));
        }
        for checkpoint in &context.stale {
            let mut stale = checkpoint.clone();
            stale.status = record(Value::from("stale"))?;
            let mut meta = meta()?;
            meta.run_id = checkpoint.run_id.clone();
            meta.node_id = Some(checkpoint.node_id.clone());
            events.push(meta.event(EventBody::CheckpointCaptured(Box::new(stale))));
        }
        // Every reader skips superseded plans, so a discarded turn's plan stops showing.
        for plan in &context.discarded_plans {
            let (_, run_id, node_id) = plan_parts(plan);
            let mut meta = meta()?;
            meta.run_id = run_id.cloned();
            meta.node_id = Some(node_id.clone());
            events.push(meta.event(EventBody::PlanUpdated(Box::new(superseded(plan)?))));
        }
        let nodes: HashMap<_, _> = context
            .root_nodes
            .iter()
            .map(|node| (&node.id, node))
            .collect();
        for run in &context.runs_to_rollback {
            let node = run
                .root_node_id
                .as_ref()
                .and_then(|id| nodes.get(id).copied());
            let run_meta = || {
                let mut meta = self.meta(thread_id)?;
                meta.run_id = Some(run.id.clone());
                meta.node_id = node.map(|node| node.id.clone());
                meta.provider_instance_id = Some(run.provider_instance_id.clone());
                Ok::<_, Error>(meta)
            };
            let mut rolled = run.clone();
            rolled.status = record(Value::from("rolled_back"))?;
            rolled.completed_at = Some(now);
            events.push(run_meta()?.event(EventBody::RunUpdated(Box::new(rolled))));
            if let Some(node) = node {
                let mut rolled = node.clone();
                rolled.status = record(Value::from("rolled_back"))?;
                rolled.completed_at = Some(now);
                events.push(run_meta()?.event(EventBody::NodeUpdated(Box::new(rolled))));
            }
        }
        Ok(events)
    }

    /// Deletes the snapshots of the discarded runs.
    async fn discard_snapshots(&self, context: &Context) {
        let stale: Vec<String> = context
            .stale
            .iter()
            .filter(|checkpoint| {
                checkpoint.scope_id == context.scope.id && wire(&checkpoint.status) != "missing"
            })
            .map(|checkpoint| ordinal_ref(&checkpoint.scope_id, checkpoint.ordinal_within_scope))
            .collect();
        if !stale.is_empty() {
            let _lock = self.inner.folders.lock(&context.scope.cwd).await;
            let deleted = self
                .inner
                .checkpoints
                .delete_refs(Path::new(&context.scope.cwd), &stale)
                .await;
            if let Err(error) = deleted {
                tracing::warn!(thread_id = %context.thread.id, %error, "Edit from here kept stale checkpoint refs");
            }
        }
        if context.runs_to_rollback.is_empty() {
            return;
        }
        let repositories = match self
            .repository_scopes(&context.scope, &context.thread)
            .await
        {
            Ok(found) => found.unwrap_or_default(),
            Err(error) => {
                tracing::warn!(%error, "Stale repository snapshots kept");
                return;
            }
        };
        for scope in repositories {
            let refs: Vec<String> = context
                .runs_to_rollback
                .iter()
                .map(|run| ordinal_ref(&scope.id, run.ordinal))
                .collect();
            let _lock = self.inner.folders.lock(&scope.cwd).await;
            self.inner.folders.forget_repository(&scope.id);
            let deleted = self
                .inner
                .checkpoints
                .delete_refs(Path::new(&scope.cwd), &refs)
                .await;
            if let Err(error) = deleted {
                tracing::warn!(scope_id = %scope.id, %error, "Stale repository snapshots kept");
            }
        }
    }
}
