//! Runs and their steps. A row is one JSON record; the columns beside it are for finding it.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use vanish_contracts as wire;
use vanish_db::Schema;
use vanish_db::rusqlite::{Connection, OptionalExtension as _, Params, Transaction, params};

use super::Error;
use crate::host::{AgentLaunch, AgentTurn};

pub const SCHEMA: Schema = Schema {
    owner: "workflows",
    steps: &[
        "
        CREATE TABLE workflow_runs (
            run_id TEXT PRIMARY KEY,
            workflow TEXT NOT NULL,
            key TEXT NOT NULL,
            status TEXT NOT NULL,
            started_at TEXT NOT NULL,
            ended_at TEXT,
            parent_run_id TEXT,
            resumes_at INTEGER,
            ending INTEGER NOT NULL,
            subject_kind TEXT, subject_key TEXT, subject_url TEXT,
            record TEXT NOT NULL,
            input TEXT NOT NULL,
            result TEXT,
            UNIQUE (workflow, key)
        );
        CREATE INDEX workflow_runs_status ON workflow_runs (status, started_at);
        CREATE INDEX workflow_runs_started ON workflow_runs (started_at);
        CREATE INDEX workflow_runs_parent ON workflow_runs (parent_run_id);
        CREATE TABLE workflow_steps (
            run_id TEXT NOT NULL,
            name TEXT NOT NULL,
            seq INTEGER NOT NULL,
            open INTEGER NOT NULL,
            due_at INTEGER,
            channel TEXT,
            kind TEXT NOT NULL,
            record TEXT NOT NULL,
            PRIMARY KEY (run_id, name)
        );
        CREATE INDEX workflow_steps_kind ON workflow_steps (kind) WHERE open = 1;
        CREATE INDEX workflow_steps_due ON workflow_steps (due_at)
            WHERE open = 1 AND due_at IS NOT NULL;
        CREATE INDEX workflow_steps_channel ON workflow_steps (channel)
            WHERE open = 1 AND channel IS NOT NULL;
        CREATE TABLE workflow_places (
            seq INTEGER PRIMARY KEY AUTOINCREMENT,
            pool TEXT NOT NULL,
            run_id TEXT NOT NULL,
            path TEXT NOT NULL,
            state TEXT NOT NULL,
            size INTEGER NOT NULL,
            UNIQUE (run_id, path)
        );
        CREATE INDEX workflow_places_pool ON workflow_places (pool, seq);
        CREATE TABLE workflow_signals (
            run_id TEXT,
            workflow TEXT,
            channel TEXT NOT NULL,
            value TEXT NOT NULL,
            expires_at INTEGER NOT NULL
        );
        CREATE TABLE workflow_signal_ids (id TEXT PRIMARY KEY, expires_at INTEGER NOT NULL);
        CREATE TABLE workflow_triggers (id TEXT PRIMARY KEY, next_at TEXT NOT NULL);
        CREATE TABLE workflow_hooks (hook_id TEXT PRIMARY KEY, token TEXT NOT NULL);
        CREATE TABLE workflow_pruned_keys (
            workflow TEXT NOT NULL, key TEXT NOT NULL, PRIMARY KEY (workflow, key)
        );
        CREATE TABLE workflow_sources (hash TEXT PRIMARY KEY, source TEXT NOT NULL);
        CREATE TABLE workflow_references (
            run_id TEXT NOT NULL,
            kind TEXT NOT NULL,
            key TEXT NOT NULL,
            url TEXT,
            record TEXT NOT NULL,
            PRIMARY KEY (run_id, kind, key)
        );
        CREATE INDEX workflow_references_key ON workflow_references (key);
    ",
        "CREATE TABLE workflow_agent_stops (key TEXT PRIMARY KEY, record TEXT NOT NULL);",
    ],
};

/// How a run is to end once `on_end` has run.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Ending {
    pub status: wire::WorkflowRunStatus,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Run {
    pub run_id: String,
    pub workflow: String,
    pub version: u32,
    pub key: String,
    /// Names the file the run started with.
    pub source: String,
    pub status: wire::WorkflowRunStatus,
    pub title: String,
    pub detail: Option<String>,
    /// The result, shortened for lists.
    pub preview: Option<Value>,
    pub pauses: u32,
    pub resumes_at: Option<i64>,
    pub parent_run_id: Option<String>,
    pub parent_step: Option<String>,
    pub tags: Vec<String>,
    pub subject: Option<wire::WorkflowRunSubject>,
    /// Set while `on_end` is still to run.
    pub ending: Option<Ending>,
    pub started_at: String,
    pub updated_at: String,
    pub ended_at: Option<String>,
}

impl Run {
    pub fn ended(&self) -> bool {
        self.ended_at.is_some()
    }
}

/// What a step needs to carry on after a restart.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum State {
    #[default]
    Done,
    Command,
    Agent {
        round: u32,
        correction: u32,
        /// Where the start was sent, frozen before the file can change under it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        launch: Option<AgentLaunch>,
        turn: Option<AgentTurn>,
        /// What to say instead of the brief: a correction.
        brief: Option<String>,
        deadline: Option<i64>,
    },
    Ask {
        request: Value,
        kind: Option<String>,
        /// Choices that need a reason.
        needs_reason: Vec<String>,
    },
    Wait {
        returns: Option<Value>,
    },
    Sleep,
    PullRequest {
        host: String,
        repository: String,
        number: u64,
        until: String,
        /// Since when GitHub has listed no checks.
        no_checks_since: Option<i64>,
    },
    Child {
        run_id: String,
    },
    Pool {
        path: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Step {
    pub name: String,
    pub kind: wire::WorkflowStepKind,
    pub status: wire::WorkflowStepStatus,
    pub seq: u32,
    pub attempts: u32,
    /// `done`, `failed`, `timeout`, or how an invoked run ended.
    pub outcome: String,
    pub output: Value,
    pub error: Option<String>,
    pub detail: Option<String>,
    pub thread_id: Option<String>,
    pub environment_id: Option<String>,
    pub said: Option<String>,
    pub state: State,
    /// What a signal or an answer brought, until the run takes it up.
    pub woke: Option<Value>,
    pub due_at: Option<i64>,
    pub channel: Option<String>,
    pub started_at: String,
    pub ended_at: Option<String>,
}

impl Step {
    pub fn new(name: &str, kind: wire::WorkflowStepKind, state: State, now: &str) -> Self {
        Self {
            name: name.to_owned(),
            kind,
            status: wire::WorkflowStepStatus::Running,
            seq: 0,
            attempts: 1,
            outcome: String::new(),
            output: Value::Null,
            error: None,
            detail: None,
            thread_id: None,
            environment_id: None,
            said: None,
            state,
            woke: None,
            due_at: None,
            channel: None,
            started_at: now.to_owned(),
            ended_at: None,
        }
    }

    pub fn open(&self) -> bool {
        self.status == wire::WorkflowStepStatus::Running
    }

    pub fn complete(&mut self, outcome: &str, output: Value, now: &str) {
        self.status = wire::WorkflowStepStatus::Completed;
        outcome.clone_into(&mut self.outcome);
        self.output = output;
        self.due_at = None;
        self.woke = None;
        self.ended_at = Some(now.to_owned());
    }

    pub fn fail(&mut self, error: &str, now: &str) {
        self.complete("failed", Value::Null, now);
        self.status = wire::WorkflowStepStatus::Failed;
        self.error = Some(error.to_owned());
        self.detail = Some(error.to_owned());
    }
}

pub fn encode<T: Serialize>(value: &T) -> Result<String, Error> {
    serde_json::to_string(value).map_err(|e| Error::Data(e.to_string()))
}

pub fn decode<T: serde::de::DeserializeOwned>(text: &str) -> Result<T, Error> {
    serde_json::from_str(text).map_err(|e| Error::Data(e.to_string()))
}

/// The first column of every row, decoded from JSON.
pub fn records<T: serde::de::DeserializeOwned>(
    c: &Connection,
    sql: &str,
    params: impl Params,
) -> Result<Vec<T>, Error> {
    let mut statement = c.prepare_cached(sql)?;
    let rows = statement.query_map(params, |row| row.get::<_, String>(0))?;
    let mut all = Vec::new();
    for text in rows {
        all.push(decode(&text?)?);
    }
    Ok(all)
}

pub fn strings(c: &Connection, sql: &str, params: impl Params) -> Result<Vec<String>, Error> {
    let mut statement = c.prepare_cached(sql)?;
    let rows = statement.query_map(params, |row| row.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn run(c: &Connection, run_id: &str) -> Result<Option<Run>, Error> {
    let text: Option<String> = c
        .prepare_cached("SELECT record FROM workflow_runs WHERE run_id = ?1")?
        .query_row([run_id], |row| row.get(0))
        .optional()?;
    text.as_deref().map(decode).transpose()
}

pub fn require(c: &Connection, run_id: &str) -> Result<Run, Error> {
    run(c, run_id)?.ok_or_else(|| Error::RunNotFound(run_id.to_owned()))
}

pub fn input(c: &Connection, run_id: &str) -> Result<Value, Error> {
    let text: String = c
        .prepare_cached("SELECT input FROM workflow_runs WHERE run_id = ?1")?
        .query_row([run_id], |row| row.get(0))?;
    decode(&text)
}

pub fn result(c: &Connection, run_id: &str) -> Result<Option<Value>, Error> {
    let text: Option<String> = c
        .prepare_cached("SELECT result FROM workflow_runs WHERE run_id = ?1")?
        .query_row([run_id], |row| row.get(0))?;
    text.as_deref().map(decode).transpose()
}

pub fn insert_run(tx: &Transaction<'_>, run: &Run, input: &Value) -> Result<(), Error> {
    tx.prepare_cached(
        "INSERT INTO workflow_runs (run_id, workflow, key, status, started_at, ending, record, input)
         VALUES (?1, ?2, ?3, '', ?4, 0, '', ?5)",
    )?
    .execute(params![
        run.run_id,
        run.workflow,
        run.key,
        run.started_at,
        encode(input)?
    ])?;
    save_run(tx, run)
}

pub fn save_run(tx: &Transaction<'_>, run: &Run) -> Result<(), Error> {
    let status = serde_json::to_value(run.status).map_err(|e| Error::Data(e.to_string()))?;
    let subject = run.subject.as_ref();
    tx.prepare_cached(
        "UPDATE workflow_runs SET status = ?2, ended_at = ?3, parent_run_id = ?4, resumes_at = ?5,
             ending = ?6, subject_kind = ?7, subject_key = ?8, subject_url = ?9, record = ?10
         WHERE run_id = ?1",
    )?
    .execute(params![
        run.run_id,
        status.as_str(),
        run.ended_at,
        run.parent_run_id,
        run.resumes_at,
        run.ending.is_some(),
        subject.map(|s| &s.kind),
        subject.map(|s| &s.key),
        subject.and_then(|s| s.url.as_ref()),
        encode(run)?
    ])?;
    Ok(())
}

pub fn steps(c: &Connection, run_id: &str) -> Result<Vec<Step>, Error> {
    records(
        c,
        "SELECT record FROM workflow_steps WHERE run_id = ?1 ORDER BY seq",
        [run_id],
    )
}

pub fn step(c: &Connection, run_id: &str, name: &str) -> Result<Option<Step>, Error> {
    Ok(records(
        c,
        "SELECT record FROM workflow_steps WHERE run_id = ?1 AND name = ?2",
        [run_id, name],
    )?
    .pop())
}

pub fn save_step(tx: &Transaction<'_>, run_id: &str, step: &mut Step) -> Result<(), Error> {
    if step.seq == 0 {
        step.seq = tx
            .prepare_cached(
                "SELECT COALESCE(MAX(seq), 0) + 1 FROM workflow_steps WHERE run_id = ?1",
            )?
            .query_row([run_id], |row| row.get(0))?;
    }
    tx.prepare_cached(
        "INSERT OR REPLACE INTO workflow_steps
             (run_id, name, seq, open, due_at, channel, kind, record)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
    )?
    .execute(params![
        run_id,
        step.name,
        step.seq,
        step.open(),
        step.due_at,
        step.channel,
        state_kind(&step.state),
        encode(step)?
    ])?;
    Ok(())
}

fn state_kind(state: &State) -> &'static str {
    match state {
        State::Done => "done",
        State::Command => "command",
        State::Agent { .. } => "agent",
        State::Ask { .. } => "ask",
        State::Wait { .. } => "wait",
        State::Sleep => "sleep",
        State::PullRequest { .. } => "pullRequest",
        State::Child { .. } => "child",
        State::Pool { .. } => "pool",
    }
}

pub fn delete_step(tx: &Transaction<'_>, run_id: &str, name: &str) -> Result<(), Error> {
    tx.prepare_cached("DELETE FROM workflow_steps WHERE run_id = ?1 AND name = ?2")?
        .execute([run_id, name])?;
    Ok(())
}

pub fn delete_run(tx: &Transaction<'_>, run_id: &str) -> Result<(), Error> {
    for sql in [
        "DELETE FROM workflow_runs WHERE run_id = ?1",
        "DELETE FROM workflow_steps WHERE run_id = ?1",
        "DELETE FROM workflow_places WHERE run_id = ?1",
        "DELETE FROM workflow_signals WHERE run_id = ?1",
        "DELETE FROM workflow_references WHERE run_id = ?1",
    ] {
        tx.prepare_cached(sql)?.execute([run_id])?;
    }
    Ok(())
}

/// Takes a place in a pool if one is free and no one is ahead, or a place in the queue.
pub fn take_place(
    tx: &Transaction<'_>,
    pool: &str,
    run_id: &str,
    path: &str,
    size: u32,
) -> Result<bool, Error> {
    tx.prepare_cached(
        "INSERT INTO workflow_places (pool, run_id, path, state, size)
         VALUES (?1, ?2, ?3, 'queued', ?4)
         ON CONFLICT (run_id, path) DO UPDATE SET size = excluded.size,
             state = CASE state WHEN 'away' THEN 'queued' ELSE state END",
    )?
    .execute(params![pool, run_id, path, size])?;
    let (seq, held): (i64, bool) = tx
        .prepare_cached(
            "SELECT seq, state = 'held' FROM workflow_places WHERE run_id = ?1 AND path = ?2",
        )?
        .query_row([run_id, path], |row| Ok((row.get(0)?, row.get(1)?)))?;
    if held {
        return Ok(true);
    }
    let free = places_ahead(tx, pool, seq)? < u64::from(size);
    if free {
        tx.prepare_cached("UPDATE workflow_places SET state = 'held' WHERE seq = ?1")?
            .execute([seq])?;
    }
    Ok(free)
}

/// How many hold a place or queue before `seq`.
pub fn places_ahead(c: &Connection, pool: &str, seq: i64) -> Result<u64, Error> {
    let ahead: i64 = c
        .prepare_cached(
            "SELECT COUNT(*) FROM workflow_places
             WHERE pool = ?1 AND (state = 'held' OR (state = 'queued' AND seq < ?2))",
        )?
        .query_row(params![pool, seq], |row| row.get(0))?;
    Ok(ahead.unsigned_abs())
}

/// Gives back a run's places, one or all, and names the runs queued for those pools.
pub fn leave_places(
    tx: &Transaction<'_>,
    run_id: &str,
    path: Option<&str>,
) -> Result<Vec<String>, Error> {
    let pools = strings(
        tx,
        "SELECT DISTINCT pool FROM workflow_places WHERE run_id = ?1 AND (?2 IS NULL OR path = ?2)",
        params![run_id, path],
    )?;
    tx.prepare_cached(
        "DELETE FROM workflow_places WHERE run_id = ?1 AND (?2 IS NULL OR path = ?2)",
    )?
    .execute(params![run_id, path])?;
    waiting_on(tx, &pools)
}

pub fn waiting_on(c: &Connection, pools: &[String]) -> Result<Vec<String>, Error> {
    let mut runs = Vec::new();
    for pool in pools {
        runs.extend(strings(
            c,
            "SELECT run_id FROM workflow_places WHERE pool = ?1 AND state = 'queued' ORDER BY seq",
            [pool],
        )?);
    }
    runs.dedup();
    Ok(runs)
}

/// A paused run gives up its places but keeps its turn in line.
pub fn step_away(tx: &Transaction<'_>, run_id: &str) -> Result<Vec<String>, Error> {
    let pools = strings(
        tx,
        "SELECT DISTINCT pool FROM workflow_places WHERE run_id = ?1",
        [run_id],
    )?;
    tx.prepare_cached("UPDATE workflow_places SET state = 'away' WHERE run_id = ?1")?
        .execute([run_id])?;
    waiting_on(tx, &pools)
}

pub fn note_reference(
    tx: &Transaction<'_>,
    run_id: &str,
    step: Option<&str>,
    mut reference: wire::WorkflowRunReference,
) -> Result<(), Error> {
    let kept: Option<String> = tx
        .prepare_cached(
            "SELECT record FROM workflow_references WHERE run_id = ?1 AND kind = ?2 AND key = ?3",
        )?
        .query_row([run_id, &reference.kind, &reference.key], |row| row.get(0))
        .optional()?;
    if let Some(kept) = kept.as_deref() {
        let kept: wire::WorkflowRunReference = decode(kept)?;
        reference.steps = kept.steps;
        reference.origin = kept.origin;
        reference.state = reference.state.or(kept.state);
        reference.url = reference.url.or(kept.url);
        if reference.title.is_empty() {
            reference.title = kept.title;
        }
    }
    if let Some(step) = step
        && !reference.steps.iter().any(|s| s == step)
    {
        reference.steps.push(step.to_owned());
    }
    tx.prepare_cached(
        "INSERT OR REPLACE INTO workflow_references (run_id, kind, key, url, record)
         VALUES (?1, ?2, ?3, ?4, ?5)",
    )?
    .execute(params![
        run_id,
        reference.kind,
        reference.key,
        reference.url,
        encode(&reference)?
    ])?;
    Ok(())
}
