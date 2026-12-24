use serde_json::Value;
use vanish_contracts::{
    CommandId, OrchestrationV2Run, OrchestrationV2RunStatus as RunStatus, RunId, ThreadId,
};
use vanish_db::rusqlite::Connection;

use super::{ThreadError, Threads};
use crate::decide::View;
use crate::decide::thread_state::{context_boundary_ordinal, is_active_run};
use crate::model::{Command, DomainEvent, Error, ReceiptStatus, ServerCommand};
use crate::output_schema;
use crate::recovery::notes::cancelled_before_start;
use crate::store::reads;

/// The run that owes a result: the running one, or the newest one asked for a result whose turn
/// ended without it, as long as the agent's conversation still reaches it.
fn owing_run(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<(bool, Option<OrchestrationV2Run>), Error> {
    let view = View::new(conn);
    let mut live = view.live_runs(thread_id)?;
    live.retain(is_active_run);
    let Some(active) = live.pop() else {
        return Ok((false, None));
    };
    if active.output_schema.is_some() {
        return Ok((true, Some(active)));
    }
    let asked: Vec<OrchestrationV2Run> = view.bodies(
        "runs",
        "SELECT body FROM runs WHERE thread_id = ?1 AND status <> 'queued'
           AND json_extract(body, '$.outputSchema') IS NOT NULL
         ORDER BY ordinal DESC LIMIT 20",
        [thread_id.as_str()],
    )?;
    let owing = asked
        .into_iter()
        .find(|run| !cancelled_before_start(run))
        .filter(|run| run.status == RunStatus::Completed && run.output.is_none());
    let Some(owing) = owing else {
        return Ok((true, None));
    };
    let (runs, prompts) = view.context_lineage(thread_id, &[owing.ordinal])?;
    let forgotten = runs
        .iter()
        .any(|later| later.fresh_context == Some(true) && later.ordinal > owing.ordinal)
        && context_boundary_ordinal(&runs, &prompts) > owing.ordinal;
    Ok((true, (!forgotten).then_some(owing)))
}

/// The run an earlier call with this command id handed its result to.
fn submitted(conn: &Connection, command_id: &CommandId) -> Result<Option<RunId>, Error> {
    let accepted = reads::receipt(conn, command_id)?
        .is_some_and(|receipt| receipt.status == ReceiptStatus::Accepted);
    if !accepted {
        return Ok(None);
    }
    Ok(reads::events_by_command(conn, command_id)?
        .into_iter()
        .find_map(|stored| match stored.event {
            DomainEvent::RunOutputSubmitted(event) => event.run_id,
            _ => None,
        }))
}

impl Threads {
    /// Hands in the result a run was asked for, once it fits the run's schema.
    pub async fn submit_output(
        &self,
        thread_id: &ThreadId,
        command_id: CommandId,
        json: &str,
    ) -> Result<RunId, ThreadError> {
        let (id, command) = (thread_id.clone(), command_id.clone());
        let (earlier, (active, run)) = self
            .env
            .store
            .read(move |conn| Ok((submitted(conn, &command)?, owing_run(conn, &id)?)))
            .await?;
        // A retry answers for the run it went to, which a later run may have followed.
        if let Some(run_id) = earlier {
            return Ok(run_id);
        }
        let rejected = |problem: &str, cause: Option<String>| ThreadError::OutputRejected {
            thread_id: thread_id.clone(),
            problem: problem.to_owned(),
            cause,
        };
        let asked = run
            .filter(|_| active)
            .and_then(|run| Some((run.id, run.output_schema?)));
        let Some((run_id, schema)) = asked else {
            return Err(rejected(
                "This turn was not asked for a result. Reply in your message instead.",
                None,
            ));
        };
        let value: Value = serde_json::from_str(json)
            .map_err(|_| rejected("`json` is not valid JSON text.", None))?;
        let schema = Value::Object(schema.into_iter().collect());
        if let Some(cause) = output_schema::mismatch(&schema, &value) {
            return Err(rejected(
                "The result does not match the schema.",
                Some(cause),
            ));
        }
        self.dispatch(Command::from(ServerCommand::RunOutputSubmit {
            command_id,
            thread_id: thread_id.clone(),
            run_id: run_id.clone(),
            value,
        }))
        .await?;
        Ok(run_id)
    }
}
