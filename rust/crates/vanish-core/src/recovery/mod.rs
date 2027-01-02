//! What stored state needs at start and at stop. No provider process outlives the server, so
//! whatever a process was doing is ended here, once, and what may go on by itself is queued.
//!
//! At start: [`at_start`], then the reactions' own recovery, then the effects. At stop: stop the
//! effects, [`prepare_for_shutdown`], stop the sessions, [`after_shutdown`]; a failure of one step
//! must not keep the next from running.

mod continuation;
pub(crate) mod notes;
mod reads;
mod reconcile;
pub(crate) mod turn_notes;

pub use continuation::continue_restarted_run;
pub(crate) use turn_notes::{TurnNotes, turn_context_notes};

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use vanish_contracts::{
    DateTimeUtc, OrchestrationV2ProviderTurnStatus as TurnStatus, OrchestrationV2Run,
    OrchestrationV2RunStatus as RunStatus, ProviderInstanceId,
};
use vanish_db::rusqlite::Connection;

use crate::Env;
use crate::decide::limit_recovery;
use crate::decide::thread_state::latest_provider_turn_for_attempt;
use crate::model::{EffectRequest, Error, PendingEffect};
use crate::store::reads as records;
use continuation::continuation_run;
use reads::State;
use reconcile::Trigger;

/// What one recovery did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Recovered {
    /// Threads that had unfinished work.
    pub threads: usize,
    /// Of these, the ones whose records cannot be read. They are left as they are.
    pub unreadable: usize,
    pub ended_runs: usize,
    pub stopped_sessions: usize,
    pub closed_requests: usize,
    pub cancelled_effects: usize,
    pub requeued_effects: usize,
}

/// Threads one transaction reconciles at stop, when nobody is waiting to use them.
const SHUTDOWN_GROUP: usize = 32;

/// Ends what the last process left unfinished and queues what goes on. Effects must not run
/// before it returns.
pub async fn at_start(env: &Env) -> Result<Recovered, Error> {
    reconcile(env, Trigger::Startup).await
}

/// Ends what is still unfinished once every session has stopped.
pub async fn after_shutdown(env: &Env) -> Result<Recovered, Error> {
    reconcile(env, Trigger::Shutdown).await
}

fn is_unreadable(error: &Error) -> bool {
    matches!(error, Error::StoredRecord { .. } | Error::Projection { .. })
}

async fn reconcile(env: &Env, trigger: Trigger) -> Result<Recovered, Error> {
    let size = match trigger {
        Trigger::Startup => 1,
        Trigger::Shutdown => SHUTDOWN_GROUP,
    };
    let mut groups = env
        .store
        .read(move |conn| reads::groups(conn, size))
        .await?;
    let mut recovered = Recovered {
        threads: groups.iter().map(Vec::len).sum(),
        ..Recovered::default()
    };
    let mut resends = Vec::new();
    groups.reverse();
    while let Some(mut group) = groups.pop() {
        let unreadable = Arc::new(OnceLock::new());
        let (env_in, failed, ids) = (env.clone(), Arc::clone(&unreadable), group.clone());
        let done = env
            .store
            .transact(move |tx| {
                let mut stopped = HashMap::new();
                let settings = env_in.settings.settings();
                let mut outcomes = Vec::with_capacity(ids.len());
                for (index, thread_id) in ids.iter().enumerate() {
                    let now = env_in.clock.now();
                    outcomes.extend(
                        reconcile::thread(
                            tx,
                            &*env_in.ids,
                            &settings,
                            thread_id,
                            trigger,
                            &mut stopped,
                            now,
                        )
                        .inspect_err(|_| {
                            let _ = failed.set(index);
                        })?,
                    );
                }
                Ok(outcomes)
            })
            .await;
        match done {
            Ok(outcomes) => {
                for outcome in outcomes {
                    recovered.ended_runs += outcome.ended_runs;
                    recovered.stopped_sessions += outcome.stopped_sessions;
                    recovered.closed_requests += outcome.closed_requests;
                    recovered.cancelled_effects += outcome.cancelled_effects;
                    resends.extend(outcome.resends);
                }
            }
            // The whole group rolled back. Retry its healthy threads together.
            Err(error) if is_unreadable(&error) => {
                let Some(&index) = unreadable.get() else {
                    return Err(error);
                };
                let thread_id = group.remove(index);
                tracing::error!(%thread_id, %error, "A thread could not be recovered");
                recovered.unreadable += 1;
                if !group.is_empty() {
                    groups.push(group);
                }
            }
            Err(error) => return Err(error),
        }
    }
    let now = env.clock.now();
    let effects = env
        .store
        .transact(move |tx| {
            let effects = tx.reconcile_after_process_loss(now)?;
            // It cancels every start that is still queued, so these come after it.
            tx.enqueue(&resends, now)?;
            Ok(effects)
        })
        .await?;
    recovered.cancelled_effects += effects.cancelled;
    recovered.requeued_effects = effects.requeued;
    Ok(recovered)
}

/// Queues the continuations of turns that run now, while their sessions still live. A restart
/// they cause does not count against the turn. Call it when no effect runs any more.
pub async fn prepare_for_shutdown(env: &Env) -> Result<(), Error> {
    let settings = env.settings.settings();
    if !settings.continue_threads_after_server_update
        && !settings
            .project_settings_overrides
            .values()
            .any(|overrides| overrides.continue_threads_after_server_update == Some(true))
    {
        return Ok(());
    }
    let thread_ids = env
        .store
        .read(|conn| reads::thread_ids(conn, reads::CONTINUABLE))
        .await?;
    for thread_id in thread_ids {
        let (settings, id, now) = (Arc::clone(&settings), thread_id.clone(), env.clock.now());
        let prepared = env
            .store
            .transact(move |tx| {
                let thread = records::thread(tx.conn(), &id)?;
                if !thread
                    .is_some_and(|thread| continuation::is_enabled(&settings, &thread.project_id))
                {
                    return Ok(());
                }
                let Some(mut state) = State::read(tx.conn(), &id)? else {
                    return Ok(());
                };
                reconcile::rewind_unaccepted(tx.conn(), &mut state)?;
                let Some(run) = continuation_run(&state, &state.sessions, now) else {
                    return Ok(());
                };
                let effect = PendingEffect {
                    id: format!("effect:restart-continuation:{}", run.id),
                    command_id: reconcile::command_id(format!(
                        "command:restart-prepare:{}",
                        run.id
                    ))?,
                    thread_id: id.clone(),
                    request: EffectRequest::ProviderRuntimeContinue {
                        source_run_id: run.id.clone(),
                        process_loss_count: Some(0),
                        cause: None,
                    },
                    available_at: None,
                };
                tx.enqueue(&[effect], now)
            })
            .await;
        if let Err(error) = prepared {
            tracing::warn!(%thread_id, %error, "A restart continuation could not be prepared");
        }
    }
    Ok(())
}

/// How the turn of a run that a recovery cut had already ended. The provider's end and the run's are
/// two writes, and a crash between them leaves a finished turn in a cancelled run. `None` when the
/// turn was cut too, or someone had asked it to stop.
pub fn end_before_cut(
    conn: &Connection,
    run: &OrchestrationV2Run,
) -> Result<Option<RunStatus>, Error> {
    if run.status != RunStatus::Cancelled || reads::stop_requested(conn, &run.id)? {
        return Ok(None);
    }
    let turns = records::provider_turns(conn, &run.thread_id)?;
    let turn = latest_provider_turn_for_attempt(&turns, run.active_attempt_id.as_ref());
    Ok(turn
        .filter(|turn| turn.prompt_dropped.is_none())
        .and_then(|turn| match turn.status {
            TurnStatus::Completed => Some(RunStatus::Completed),
            TurnStatus::Failed => Some(RunStatus::Failed),
            _ => None,
        }))
}

/// An account that a usage limit holds now, as far as the stored runs tell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveLimit {
    pub provider_instance_id: ProviderInstanceId,
    /// Absent when the provider named no reset.
    pub reset_at: Option<String>,
    pub updated_at: DateTimeUtc,
    pub model: String,
}

/// The usage limits that still hold. The turn starts must know them before the first one runs, or
/// a task that waits for its account is sent straight into the limit again.
pub fn active_usage_limits(conn: &Connection, now: DateTimeUtc) -> Result<Vec<ActiveLimit>, Error> {
    let mut limits = Vec::new();
    for thread_id in limit_recovery::limited_threads(conn)? {
        let limit = match limit_recovery::active_limit(conn, &thread_id, now) {
            // The server starts with a damaged thread too.
            Err(error) if is_unreadable(&error) => {
                tracing::error!(%thread_id, %error, "whether a chat is at its limit could not be read");
                continue;
            }
            limit => limit?,
        };
        limits.extend(limit.map(|(thread, run, reset_at)| ActiveLimit {
            provider_instance_id: thread.provider_instance_id,
            reset_at,
            updated_at: run.completed_at.unwrap_or(thread.updated_at),
            model: run.model_selection.model,
        }));
    }
    Ok(limits)
}

#[cfg(test)]
mod tests;
