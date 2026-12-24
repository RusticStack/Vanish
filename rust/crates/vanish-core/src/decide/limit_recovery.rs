//! Usage-limit recovery (`usageLimitRecovery.ts`, the candidates of `ProjectionStore`): which
//! failed runs wait for a reset, what is written when one is found, and when it is due. Read from
//! the rows of one thread, so a restart finds the same answer. Package D.

use vanish_contracts::{
    CommandId, DateTimeUtc, OrchestrationV2AppThread,
    OrchestrationV2AppThreadLineageRelationshipToParent as Relationship,
    OrchestrationV2AppThreadSettledOverride as Settled, OrchestrationV2LimitRecovery,
    OrchestrationV2ProviderFailureClass as FailureClass, OrchestrationV2ProviderSession,
    OrchestrationV2Run, OrchestrationV2RunStatus as RunStatus, OrchestrationV2TurnItem, RunId,
    ServerSettings, ThreadId,
};
use vanish_db::rusqlite::{Connection, OptionalExtension as _, Params};

use super::thread_state;
use crate::model::Error;
use crate::store::reads;

/// A reset older than this when it is first seen is not armed any more.
pub(crate) const MAX_OVERDUE_ARM_MS: i64 = 24 * 60 * 60 * 1000;

/// Which failures count.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Options {
    pub auto_resume: bool,
    pub snooze: bool,
    /// Also the armed resumes that are not due yet.
    pub include_pending_resumes: bool,
}

/// A thread whose last run a usage limit stopped.
#[derive(Debug, Clone)]
pub(crate) struct Candidate {
    pub thread: OrchestrationV2AppThread,
    pub run: OrchestrationV2Run,
    /// The provider's reset, or the backoff of a refused continuation.
    pub reset_at: Option<String>,
    /// Set for a continuation the provider refused with no later reset.
    pub refused_continuation_of: Option<RunId>,
}

/// What the recovery does with a candidate now.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Step {
    /// Record the reset on the thread.
    Arm {
        command_id: CommandId,
        recovery: OrchestrationV2LimitRecovery,
    },
    /// The reset passed: send "Continue where you left off."
    Resume {
        command_id: CommandId,
        request_id: Option<CommandId>,
    },
}

fn body<T: serde::de::DeserializeOwned>(
    conn: &Connection,
    thread_id: &ThreadId,
    sql: &str,
    params: impl Params,
) -> Result<Vec<T>, Error> {
    let mut statement = conn.prepare_cached(sql)?;
    let mut rows = statement.query(params)?;
    let mut found = Vec::new();
    while let Some(row) = rows.next()? {
        let text: String = row.get(0)?;
        found.push(
            serde_json::from_str(&text).map_err(|error| Error::Projection {
                thread_id: thread_id.clone(),
                cause: Some(error.to_string()),
            })?,
        );
    }
    Ok(found)
}

/// The run that ran last (`latestExecutedRun`), read without the thread's whole history.
pub(crate) fn latest_executed_run(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Option<OrchestrationV2Run>, Error> {
    Ok(body(
        conn,
        thread_id,
        "SELECT body FROM runs WHERE thread_id = ?1 AND status <> 'queued'
           AND NOT (status = 'cancelled' AND json_extract(body, '$.startedAt') IS NULL)
         ORDER BY completed_at IS NULL DESC, completed_at DESC, ordinal DESC, id DESC LIMIT 1",
        [thread_id.as_str()],
    )?
    .pop())
}

fn run_by_id(
    conn: &Connection,
    thread_id: &ThreadId,
    run_id: &RunId,
) -> Result<Option<OrchestrationV2Run>, Error> {
    Ok(body(
        conn,
        thread_id,
        "SELECT body FROM runs WHERE id = ?1 AND thread_id = ?2",
        [run_id.as_str(), thread_id.as_str()],
    )?
    .pop())
}

fn run_errors(
    conn: &Connection,
    run: &OrchestrationV2Run,
) -> Result<Vec<OrchestrationV2TurnItem>, Error> {
    body(
        conn,
        &run.thread_id,
        "SELECT body FROM items WHERE run_id = ?1 AND type = 'error' AND status = 'failed'",
        [run.id.as_str()],
    )
}

/// A usage-limit failure of a run, and whether its reset is after the run ended.
struct RunLimit {
    reset_at: Option<String>,
    later: bool,
    message: String,
}

fn run_limit(conn: &Connection, run: &OrchestrationV2Run) -> Result<Option<RunLimit>, Error> {
    let errors = run_errors(conn, run)?;
    let Some(failure) = thread_state::latest_root_provider_failure(run, &errors) else {
        return Ok(None);
    };
    if failure.class != FailureClass::UsageLimit {
        return Ok(None);
    }
    let reset_at = failure.reset_at.clone().flatten();
    let ended = run.completed_at.unwrap_or(run.requested_at);
    let later = reset_at
        .as_deref()
        .and_then(DateTimeUtc::parse)
        .is_some_and(|reset| reset > ended);
    Ok(Some(RunLimit {
        reset_at,
        later,
        message: failure.message.clone(),
    }))
}

/// A newer error of the thread's session replaces the run's failure (`threadErrorSummary`).
fn session_error(
    conn: &Connection,
    thread: &OrchestrationV2AppThread,
) -> Result<Option<String>, Error> {
    let sessions: Vec<OrchestrationV2ProviderSession> = reads::provider_sessions(conn, &thread.id)?;
    Ok(sessions
        .into_iter()
        .filter(|session| session.provider_instance_id == thread.provider_instance_id)
        .max_by(|left, right| (left.updated_at, &left.id).cmp(&(right.updated_at, &right.id)))
        .and_then(|session| session.last_error))
}

/// Whether the thread still shows the usage limit that ended `run`, and not a newer error.
pub(crate) fn shows_limit(
    conn: &Connection,
    thread: &OrchestrationV2AppThread,
    run: &OrchestrationV2Run,
) -> Result<bool, Error> {
    let Some(limit) = run_limit(conn, run)? else {
        return Ok(false);
    };
    Ok(session_error(conn, thread)?.is_none_or(|error| error == limit.message))
}

/// A run a refused continuation retried that was itself one (`refusedSourceOf`).
fn refused_source(
    conn: &Connection,
    thread_id: &ThreadId,
    from: &OrchestrationV2Run,
) -> Result<Option<OrchestrationV2Run>, Error> {
    let Some(source) = &from.usage_limit_continuation_of_run_id else {
        return Ok(None);
    };
    let Some(run) = run_by_id(conn, thread_id, source)? else {
        return Ok(None);
    };
    if run.status != RunStatus::Failed || run.usage_limit_continuation_of_run_id.is_none() {
        return Ok(None);
    }
    Ok(run_limit(conn, &run)?
        .is_some_and(|limit| !limit.later)
        .then_some(run))
}

fn is_after(at: Option<&str>, now: DateTimeUtc) -> bool {
    at.and_then(DateTimeUtc::parse).is_some_and(|at| at > now)
}

/// Whether a subagent's parent left it behind (settled, archived or deleted).
fn abandoned(conn: &Connection, thread: &OrchestrationV2AppThread) -> Result<bool, Error> {
    if thread.lineage.relationship_to_parent != Some(Relationship::Subagent) {
        return Ok(false);
    }
    let Some(parent_id) = &thread.lineage.parent_thread_id else {
        return Ok(false);
    };
    Ok(reads::thread(conn, parent_id)?.is_some_and(|parent| {
        parent.settled_override == Some(Settled::Settled)
            || parent.archived_at.is_some()
            || parent.deleted_at.is_some()
    }))
}

fn asks(conn: &Connection, thread_id: &ThreadId) -> Result<bool, Error> {
    Ok(conn
        .prepare_cached(
            "SELECT 1 FROM records WHERE thread_id = ?1 AND kind = 'request' AND status = 'pending'
             LIMIT 1",
        )?
        .query_row([thread_id.as_str()], |_| Ok(()))
        .optional()?
        .is_some())
}

/// The thread as a candidate of the recovery (`getLimitRecoveryCandidates`), if it is one.
pub(crate) fn candidate(
    conn: &Connection,
    thread_id: &ThreadId,
    options: Options,
    now: DateTimeUtc,
) -> Result<Option<Candidate>, Error> {
    let Some(thread) = reads::thread(conn, thread_id)? else {
        return Ok(None);
    };
    if thread.deleted_at.is_some()
        || thread.archived_at.is_some()
        || thread.settled_override == Some(Settled::Settled)
    {
        return Ok(None);
    }
    let Some(run) = latest_executed_run(conn, thread_id)? else {
        return Ok(None);
    };
    if run.status != RunStatus::Failed || run.provider_instance_id != thread.provider_instance_id {
        return Ok(None);
    }
    let Some(limit) = run_limit(conn, &run)? else {
        return Ok(None);
    };
    let refused = run.usage_limit_continuation_of_run_id.is_some() && !limit.later;
    let mut refusals = 0;
    if refused {
        refusals = 1;
        let mut current = run.clone();
        while let Some(source) = refused_source(conn, thread_id, &current)? {
            refusals += 1;
            if refusals > 3 {
                break;
            }
            current = source;
        }
    }
    // Three refusals in a row end the retries.
    if !limit.later && !(refused && refusals <= 3) {
        return Ok(None);
    }
    let recovery = thread.limit_recovery.clone().flatten();
    let armed_for_run = recovery
        .as_ref()
        .is_some_and(|armed| armed.run_id == run.id);
    let same_reset =
        recovery.as_ref().map(|armed| armed.reset_at.as_str()) == limit.reset_at.as_deref();
    let resume = armed_for_run
        && (same_reset || !limit.later)
        && recovery.as_ref().is_some_and(|armed| {
            armed.auto_resume
                && (options.include_pending_resumes
                    || (!is_after(Some(&armed.reset_at), now)
                        && thread
                            .snoozed_until
                            .flatten()
                            .is_none_or(|until| until <= now)))
        });
    let arm = (!armed_for_run || (!same_reset && limit.later))
        && (options.auto_resume
            || (options.snooze && is_after(limit.reset_at.as_deref(), now))
            || (refused
                && recovery.as_ref().is_some_and(|armed| {
                    armed.auto_resume
                        && run.usage_limit_continuation_of_run_id.as_ref() == Some(&armed.run_id)
                })))
        && !abandoned(conn, &thread)?;
    if !(resume || arm) || asks(conn, thread_id)? {
        return Ok(None);
    }
    if session_error(conn, &thread)?.is_some_and(|error| error != limit.message) {
        return Ok(None);
    }
    let (reset_at, refused_continuation_of) = match &run.usage_limit_continuation_of_run_id {
        Some(source) if refusals > 0 => (
            thread_state::refused_continuation_retry_at(
                run.completed_at.unwrap_or(run.requested_at),
                refusals,
            ),
            Some(source.clone()),
        ),
        _ => (limit.reset_at, None),
    };
    Ok(Some(Candidate {
        thread,
        run,
        reset_at,
        refused_continuation_of,
    }))
}

/// The threads a recovery can concern: the last run failed at a usage limit, or one is armed.
/// [`candidate`] decides about each.
pub(crate) const CANDIDATES: &str = "SELECT item.thread_id FROM items AS item
     JOIN runs AS run ON run.id = item.run_id
     WHERE item.type = 'error' AND item.status = 'failed'
       AND json_extract(item.body, '$.failure.class') = 'usage_limit'
       AND run.status = 'failed'
       AND NOT EXISTS (SELECT 1 FROM runs AS later WHERE later.thread_id = run.thread_id
         AND later.ordinal > run.ordinal AND later.status <> 'queued')
   UNION SELECT id FROM threads
     WHERE deleted_at IS NULL AND json_extract(body, '$.limitRecovery') IS NOT NULL";

const ARMED: &str =
    "SELECT json_extract(body, '$.limitRecovery.resetAt'), json_extract(body, '$.snoozedUntil')
     FROM threads
     WHERE deleted_at IS NULL AND json_extract(body, '$.limitRecovery') IS NOT NULL
       AND json_extract(body, '$.limitRecovery.autoResume') = 1";

/// A limit without a reset counts this long after the run it stopped.
const UNDATED_LIMIT_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// The thread, the run a usage limit stopped last and the limit's reset, while the limit still
/// holds (`getLimitRecoveryCandidates` with `activeLimitsOnly`).
pub(crate) fn active_limit(
    conn: &Connection,
    thread_id: &ThreadId,
    now: DateTimeUtc,
) -> Result<Option<(OrchestrationV2AppThread, OrchestrationV2Run, Option<String>)>, Error> {
    let Some(thread) = reads::thread(conn, thread_id)?.filter(|thread| thread.deleted_at.is_none())
    else {
        return Ok(None);
    };
    let Some(run) = latest_executed_run(conn, thread_id)?.filter(|run| {
        run.status == RunStatus::Failed && run.provider_instance_id == thread.provider_instance_id
    }) else {
        return Ok(None);
    };
    let Some(limit) = run_limit(conn, &run)? else {
        return Ok(None);
    };
    let holds = match &limit.reset_at {
        Some(reset_at) => is_after(Some(reset_at), now),
        None => run
            .completed_at
            .is_some_and(|at| at.epoch_millis() > now.epoch_millis() - UNDATED_LIMIT_MS),
    };
    if !holds || session_error(conn, &thread)?.is_some_and(|error| error != limit.message) {
        return Ok(None);
    }
    Ok(Some((thread, run, limit.reset_at)))
}

/// Every thread that has a usage-limit failure at all; [`candidate`] decides about each.
pub(crate) fn limited_threads(conn: &Connection) -> Result<Vec<ThreadId>, Error> {
    let mut statement = conn.prepare_cached(
        "SELECT DISTINCT thread_id FROM items WHERE type = 'error' AND status = 'failed'
           AND json_extract(body, '$.failure.class') = 'usage_limit'",
    )?;
    let ids = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(ids
        .into_iter()
        .filter_map(|id| ThreadId::new(id).ok())
        .collect())
}

/// The command a candidate calls for now (`limitRecoveryCommand`).
pub(crate) fn step(
    candidate: &Candidate,
    auto_resume: bool,
    snooze: bool,
    now: DateTimeUtc,
) -> Option<Step> {
    let reset_at = candidate.reset_at.as_deref()?;
    let reset = DateTimeUtc::parse(reset_at)?;
    let run = &candidate.run;
    // A window already expired when the run failed cannot start a retry loop.
    if reset <= run.completed_at.unwrap_or(run.requested_at) {
        return None;
    }
    let thread = &candidate.thread;
    let identity = format!(
        "{}:{}:{}",
        thread.id.as_str(),
        run.id.as_str(),
        reset.epoch_millis()
    );
    let recovery = thread.limit_recovery.clone().flatten();
    let armed = recovery
        .as_ref()
        .filter(|armed| armed.run_id == run.id && armed.reset_at == reset_at);
    let Some(armed) = armed else {
        if now.epoch_millis() - reset.epoch_millis() > MAX_OVERDUE_ARM_MS {
            return None;
        }
        // A per-thread resume of the run a refused continuation retries still applies.
        let resumes = auto_resume
            || recovery.as_ref().is_some_and(|armed| {
                armed.auto_resume
                    && Some(&armed.run_id) == candidate.refused_continuation_of.as_ref()
            });
        if !resumes && (!snooze || reset <= now) {
            return None;
        }
        return Some(Step::Arm {
            command_id: CommandId::new(format!("limit-arm:{identity}")).ok()?,
            recovery: OrchestrationV2LimitRecovery {
                request_id: None,
                run_id: run.id.clone(),
                reset_at: reset_at.to_owned(),
                auto_resume: resumes,
                snooze: Some(snooze && reset > now),
            },
        });
    };
    if !armed.auto_resume
        || reset > now
        || thread
            .snoozed_until
            .flatten()
            .is_some_and(|until| until > now)
    {
        return None;
    }
    let request = armed
        .request_id
        .as_ref()
        .map_or("legacy", |request| request.as_str());
    Some(Step::Resume {
        command_id: CommandId::new(format!("limit-resume:{identity}:{request}")).ok()?,
        request_id: armed.request_id.clone(),
    })
}

/// The next reset or snooze end an armed resume waits for (`getLimitRecoveryWakeAt`).
pub(crate) fn wake_at(conn: &Connection, now: DateTimeUtc) -> Result<Option<DateTimeUtc>, Error> {
    let mut statement = conn.prepare_cached(ARMED)?;
    let mut rows = statement.query([])?;
    let mut wake: Option<DateTimeUtc> = None;
    while let Some(row) = rows.next()? {
        for column in 0..2 {
            let at: Option<String> = row.get(column)?;
            if let Some(at) = at.as_deref().and_then(DateTimeUtc::parse)
                && at > now
                && wake.is_none_or(|wake| at < wake)
            {
                wake = Some(at);
            }
        }
    }
    Ok(wake)
}

/// The reset a failed run's notice shows (`usageLimitNoticeResetAt`).
fn notice_reset_at<'a>(
    run_id: &RunId,
    reset_at: Option<&'a str>,
    stopped_at: DateTimeUtc,
    recovery: Option<&'a OrchestrationV2LimitRecovery>,
    snoozed_until: Option<DateTimeUtc>,
    now: DateTimeUtc,
) -> Option<&'a str> {
    if is_after(reset_at, stopped_at) {
        return reset_at;
    }
    let Some(recovery) = recovery.filter(|recovery| recovery.run_id == *run_id) else {
        return reset_at;
    };
    let retry = DateTimeUtc::parse(&recovery.reset_at);
    let armed = recovery.auto_resume
        || (recovery.snooze == Some(true)
            && snoozed_until == retry
            && retry.is_some_and(|retry| retry > now));
    if armed && retry.is_some_and(|retry| retry > stopped_at) {
        Some(&recovery.reset_at)
    } else {
        reset_at
    }
}

/// Whether the thread's failed run waits for a reset and goes on by itself
/// (`heldForLimitRecovery` in `storageCleanup.ts`).
pub(crate) fn held(
    conn: &Connection,
    thread_id: &ThreadId,
    settings: &ServerSettings,
    now: DateTimeUtc,
) -> Result<bool, Error> {
    let Some(thread) = reads::thread(conn, thread_id)? else {
        return Ok(false);
    };
    if thread.archived_at.is_some() || thread.settled_override == Some(Settled::Settled) {
        return Ok(false);
    }
    let Some(run) = latest_executed_run(conn, thread_id)? else {
        return Ok(false);
    };
    let Some(limit) = run_limit(conn, &run)? else {
        return Ok(false);
    };
    if session_error(conn, &thread)?.is_some_and(|error| error != limit.message) {
        return Ok(false);
    }
    let stopped_at = run.completed_at.unwrap_or(run.requested_at);
    let recovery = thread.limit_recovery.clone().flatten();
    let Some(reset_at) = notice_reset_at(
        &run.id,
        limit.reset_at.as_deref(),
        stopped_at,
        recovery.as_ref(),
        thread.snoozed_until.flatten(),
        now,
    ) else {
        return Ok(false);
    };
    let Some(reset) = DateTimeUtc::parse(reset_at) else {
        return Ok(false);
    };
    if let Some(armed) = recovery
        .as_ref()
        .filter(|armed| armed.run_id == run.id && armed.reset_at == reset_at)
    {
        // An auto-resume holds until its continuation replaces the failed run.
        return Ok(armed.auto_resume || (armed.snooze == Some(true) && reset > now));
    }
    // The recovery arms this failure on its next look; hold it until then.
    if reset <= stopped_at || now.epoch_millis() - reset.epoch_millis() > MAX_OVERDUE_ARM_MS {
        return Ok(false);
    }
    Ok(settings.auto_resume_limited_threads || (settings.snooze_limited_threads && reset > now))
}
