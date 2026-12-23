//! Walking a run's file: passing over what is done and starting what comes next.

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::{Map, Value, json};
use vanish_contracts as wire;
use wire::WorkflowRunStatus as Status;
use wire::WorkflowStepKind as StepKind;

use super::def::{self, Definition, Kind, Step as Spec, Target, Tpl};
use super::store::{self, Ending, Run, State, Step};
use super::{Address, Error, Queue, Signal, Start, Workflows, cut, signals};
use crate::expr;
use crate::host::RunEventKind;
use crate::time::{self, parse_duration};

const RUN_PLACE: &str = "@run";
const PREVIEW_BYTES: usize = 2_000;
const PREVIEW_CHARS: usize = 300;

/// Where a walk got to.
#[derive(Debug)]
pub enum Flow {
    /// With the output of the last step.
    Done(Value),
    /// On something, named if the run is only waiting; `None` while a command runs.
    Blocked(Option<String>),
    Paused {
        step: String,
        reason: String,
        held: bool,
    },
    Stopped(String),
    Skipped(String),
}

/// The answer of several branches: the most urgent.
fn join(a: Flow, b: Flow) -> Flow {
    let rank = |flow: &Flow| match flow {
        Flow::Paused { .. } => 5,
        Flow::Stopped(_) => 4,
        Flow::Skipped(_) => 3,
        Flow::Blocked(None) => 2,
        Flow::Blocked(Some(_)) => 1,
        Flow::Done(_) => 0,
    };
    if rank(&b) > rank(&a) { b } else { a }
}

pub fn run_value(run: &Run) -> Value {
    json!({ "id": run.run_id, "workflow": run.workflow, "version": run.version, "key": run.key })
}

fn bound(step: &Step) -> Value {
    json!({
        "output": step.output,
        "outcome": step.outcome,
        "error": step.error,
        "thread": step.thread_id,
    })
}

fn bind(vars: &mut Map<String, Value>, id: &str, value: Value) {
    if let Some(Value::Object(steps)) = vars.get_mut("steps") {
        steps.insert(id.to_owned(), value);
    }
}

fn ids(steps: &[Spec], into: &mut Vec<String>) {
    for step in steps {
        match &step.kind {
            Kind::Parallel(inner) | Kind::Group(inner) => ids(inner, into),
            _ => into.push(step.id.clone()),
        }
    }
}

pub(super) struct Walk<'a> {
    pub(super) run: Run,
    definition: Arc<Definition>,
    pub(super) rows: HashMap<String, Step>,
    queue: &'a mut Queue,
    /// Pools held by the steps around this one.
    pools: Vec<String>,
    /// Kept up as the walk ends so `result` can read every step.
    vars: Map<String, Value>,
}

pub(super) fn paused(step: &str, reason: impl Into<String>) -> Flow {
    Flow::Paused {
        step: step.to_owned(),
        reason: reason.into(),
        held: false,
    }
}

impl Workflows {
    /// The file a run goes by: the loaded one of its name and version, else the one it began with.
    pub(super) async fn definition_of(&self, run: &Run) -> Result<Arc<Definition>, Error> {
        if let Some(found) = self.loaded().find(&run.workflow, Some(run.version)) {
            return Ok(Arc::clone(&found.definition));
        }
        if let Some(kept) = self.memory().kept.get(&run.source) {
            return Ok(Arc::clone(kept));
        }
        let hash = run.source.clone();
        let source = self
            .read(move |c| {
                Ok(store::strings(
                    c,
                    "SELECT source FROM workflow_sources WHERE hash = ?1",
                    [hash],
                )?
                .pop())
            })
            .await?;
        let definition = source
            .ok_or_else(|| Error::Data(format!("the file of run {} is gone", run.run_id)))
            .and_then(|source| {
                def::parse(&source, &run.workflow).map_err(|e| Error::Data(e.to_string()))
            })
            .map(Arc::new)?;
        self.memory()
            .kept
            .insert(run.source.clone(), Arc::clone(&definition));
        Ok(definition)
    }

    /// Moves a run as far as it can go now.
    pub(super) async fn drive(&self, run_id: &str, queue: &mut Queue) -> Result<(), Error> {
        let id = run_id.to_owned();
        let found = self
            .read(move |c| {
                let Some(run) = store::run(c, &id)? else {
                    return Ok(None);
                };
                Ok(Some((run, store::steps(c, &id)?, store::input(c, &id)?)))
            })
            .await?;
        let Some((run, rows, input)) = found else {
            return Ok(());
        };
        if run.ending.is_none() && (run.ended() || run.status == Status::Paused) {
            return Ok(());
        }
        if run.status == Status::Paused {
            return Ok(());
        }
        let definition = self.definition_of(&run).await?;
        let mut vars = Map::new();
        vars.insert("input".to_owned(), input);
        vars.insert("run".to_owned(), run_value(&run));
        vars.insert("steps".to_owned(), Value::Object(Map::new()));
        let mut walk = Walk {
            run,
            definition: Arc::clone(&definition),
            rows: rows.into_iter().map(|s| (s.name.clone(), s)).collect(),
            queue,
            pools: Vec::new(),
            vars,
        };
        if walk.run.ending.is_some() {
            return self.finish_ending(walk).await;
        }
        if let Some(limit) = definition.concurrency {
            let pool = definition.name.clone();
            let spec = def::Pool {
                name: Tpl::Value(Value::String(pool.clone())),
                limit,
            };
            if !self.take_pool(&mut walk, RUN_PLACE, &pool, &spec).await? {
                return self.blocked(walk.run, Some(format!("queue {pool}"))).await;
            }
        }
        let mut vars = walk.vars.clone();
        let flow = self
            .walk_list(&mut walk, &definition.steps, "", &mut vars)
            .await?;
        walk.vars = vars;
        match flow {
            Flow::Done(_) => {
                let result = definition.result.as_ref().map(|r| r.eval(&walk.vars));
                self.end(walk, Status::Completed, None, result).await
            }
            Flow::Stopped(reason) => {
                self.end(walk, Status::Stopped, Some(cut(&reason)), None)
                    .await
            }
            Flow::Skipped(reason) => {
                self.end(walk, Status::Skipped, Some(cut(&reason)), None)
                    .await
            }
            Flow::Paused { step, reason, held } => self.pause(walk, &step, &reason, held).await,
            Flow::Blocked(detail) => self.blocked(walk.run, detail).await,
        }
    }

    async fn blocked(&self, mut run: Run, detail: Option<String>) -> Result<(), Error> {
        let status = if detail.is_some() {
            Status::Waiting
        } else {
            Status::Running
        };
        if run.status != status || run.detail != detail {
            run.status = status;
            run.detail = detail;
            run.updated_at = self.stamp();
            self.save_run(&run).await?;
        }
        Ok(())
    }

    async fn pause(
        &self,
        walk: Walk<'_>,
        step: &str,
        reason: &str,
        held: bool,
    ) -> Result<(), Error> {
        let mut run = walk.run;
        let reason = cut(&format!("{step}: {reason}"));
        run.status = Status::Paused;
        run.pauses += 1;
        run.detail = Some(reason.clone());
        run.updated_at = self.stamp();
        run.resumes_at = walk
            .definition
            .resume_after
            .get(run.pauses as usize - 1)
            .filter(|_| !held)
            .map(|after| time::millis(time::after(self.now().timestamp(), *after)));
        let saved = run.clone();
        let waiting = self
            .write(move |tx| {
                store::save_run(tx, &saved)?;
                store::step_away(tx, &saved.run_id)
            })
            .await?;
        walk.queue.extend(waiting);
        self.changed();
        self.notify(&run, RunEventKind::Paused { reason });
        Ok(())
    }

    /// The file is walked through: run `on_end`, then close the run.
    async fn end(
        &self,
        mut walk: Walk<'_>,
        status: Status,
        detail: Option<String>,
        result: Option<Value>,
    ) -> Result<(), Error> {
        walk.run.preview = result.as_ref().map(preview);
        walk.run.ending = Some(Ending { status, detail });
        walk.run.status = Status::Running;
        walk.run.detail = None;
        walk.run.updated_at = self.stamp();
        let (saved, result) = (walk.run.clone(), result.map(|r| r.to_string()));
        self.write(move |tx| {
            store::save_run(tx, &saved)?;
            tx.prepare_cached("UPDATE workflow_runs SET result = ?2 WHERE run_id = ?1")?
                .execute((&saved.run_id, result))?;
            Ok(())
        })
        .await?;
        self.finish_ending(walk).await
    }

    async fn finish_ending(&self, mut walk: Walk<'_>) -> Result<(), Error> {
        let Some(ending) = walk.run.ending.clone() else {
            return Ok(());
        };
        let cancelled = ending.status == Status::Cancelled;
        if let Some(on_end) = walk.definition.on_end.clone() {
            // A cancelled run cleans up once its running commands have ended.
            let busy = self
                .memory()
                .working
                .keys()
                .any(|(run, step)| *run == walk.run.run_id && step != &on_end.id);
            if cancelled && busy {
                return Ok(());
            }
            let mut vars = walk.vars.clone();
            for row in walk.rows.values().filter(|r| !r.open()) {
                if !row.name.contains(['.', '@']) {
                    bind(&mut vars, &row.name, bound(row));
                }
            }
            vars.insert(
                "end".to_owned(),
                json!({ "outcome": ending.status, "reason": ending.detail }),
            );
            match self.walk_step(&mut walk, &on_end, "", &mut vars).await? {
                Flow::Done(_) => {}
                Flow::Paused { step, reason, held } if !cancelled => {
                    return self.pause(walk, &step, &reason, held).await;
                }
                Flow::Paused { reason, .. } => {
                    tracing::warn!(
                        run = walk.run.run_id,
                        reason,
                        "on_end of a cancelled run failed"
                    );
                }
                _ => return Ok(()),
            }
        }
        let mut run = walk.run;
        let stamp = self.stamp();
        let announce = !cancelled;
        run.ending = None;
        run.status = ending.status;
        run.detail = ending.detail;
        run.resumes_at = None;
        run.updated_at.clone_from(&stamp);
        run.ended_at.get_or_insert(stamp);
        let (saved, kept) = (run.clone(), self.inner.host.settings().skipped_runs_kept);
        let waiting = self
            .write(move |tx| {
                store::save_run(tx, &saved)?;
                let waiting = store::leave_places(tx, &saved.run_id, None)?;
                tx.prepare_cached("DELETE FROM workflow_signals WHERE run_id = ?1")?
                    .execute([&saved.run_id])?;
                if saved.status == Status::Skipped && saved.parent_run_id.is_none() {
                    prune_skipped(tx, &saved.workflow, kept)?;
                }
                Ok(waiting)
            })
            .await?;
        self.changed();
        walk.queue.extend(waiting);
        if announce {
            walk.queue.extend(run.parent_run_id.clone());
            let outcome = serde_json::to_value(run.status)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default();
            self.notify(
                &run,
                RunEventKind::Ended {
                    outcome,
                    detail: run.detail.clone(),
                },
            );
        }
        Ok(())
    }

    async fn walk_list(
        &self,
        walk: &mut Walk<'_>,
        steps: &[Spec],
        prefix: &str,
        vars: &mut Map<String, Value>,
    ) -> Result<Flow, Error> {
        let mut last = Value::Null;
        for step in steps {
            match Box::pin(self.walk_step(walk, step, prefix, vars)).await? {
                Flow::Done(output) => last = output,
                other => return Ok(other),
            }
        }
        Ok(Flow::Done(last))
    }

    async fn take_pool(
        &self,
        walk: &mut Walk<'_>,
        path: &str,
        pool: &str,
        spec: &def::Pool,
    ) -> Result<bool, Error> {
        let row = walk
            .rows
            .values()
            .find(|r| matches!(&r.state, State::Pool { path: p } if p == path))
            .cloned();
        let (run, pool_name, at, size) = (
            walk.run.run_id.clone(),
            pool.to_owned(),
            path.to_owned(),
            spec.limit,
        );
        let placed = self
            .write(move |tx| store::take_place(tx, &pool_name, &run, &at, size))
            .await?;
        let mut row = match row {
            Some(row) => row,
            None => {
                // Repeats of one pool are told apart by a number.
                let base = format!("@pool:{pool}");
                let mut name = base.clone();
                let mut n = 1;
                while walk.rows.contains_key(&name) {
                    n += 1;
                    name = format!("{base}#{n}");
                }
                let state = State::Pool {
                    path: path.to_owned(),
                };
                let mut row = Step::new(&name, StepKind::Queue, state, &self.stamp());
                row.detail = Some(pool.to_owned());
                self.save_step(&walk.run.run_id, &mut row).await?;
                walk.rows.insert(name, row.clone());
                row
            }
        };
        if placed && row.open() {
            row.complete("placed", Value::Null, &self.stamp());
            self.save_step(&walk.run.run_id, &mut row).await?;
            walk.rows.insert(row.name.clone(), row);
        }
        Ok(placed)
    }

    async fn walk_step(
        &self,
        walk: &mut Walk<'_>,
        step: &Spec,
        prefix: &str,
        vars: &mut Map<String, Value>,
    ) -> Result<Flow, Error> {
        let name = format!("{prefix}{}", step.id);
        if let Some(condition) = &step.condition
            && !expr::truthy(&expr::eval(condition, vars))
        {
            let mut skipped = Vec::new();
            ids(std::slice::from_ref(step), &mut skipped);
            for id in skipped {
                bind(vars, &id, json!({ "outcome": "skipped" }));
            }
            return Ok(Flow::Done(Value::Null));
        }
        let Some(pool) = &step.pool else {
            return Box::pin(self.walk_kind(walk, step, &name, prefix, vars)).await;
        };
        let released = walk.rows.values().any(|r| {
            r.outcome == "done" && matches!(&r.state, State::Pool { path } if *path == name)
        });
        if released {
            return Box::pin(self.walk_kind(walk, step, &name, prefix, vars)).await;
        }
        let Some(pool_name) = pool.name.text(vars) else {
            return Ok(paused(&name, "The pool has no name."));
        };
        if walk.pools.contains(&pool_name) {
            let reason = format!("The pool {pool_name} is already held around this step.");
            return Ok(paused(&name, reason));
        }
        if !self.take_pool(walk, &name, &pool_name, pool).await? {
            return Ok(Flow::Blocked(Some(format!("queue {pool_name}"))));
        }
        walk.pools.push(pool_name);
        let flow = Box::pin(self.walk_kind(walk, step, &name, prefix, vars)).await;
        walk.pools.pop();
        let flow = flow?;
        if matches!(flow, Flow::Done(_)) {
            let (run, path) = (walk.run.run_id.clone(), name.clone());
            let waiting = self
                .write(move |tx| store::leave_places(tx, &run, Some(&path)))
                .await?;
            walk.queue.extend(waiting);
            if let Some(mut row) = walk
                .rows
                .values()
                .find(|r| matches!(&r.state, State::Pool { path } if *path == name))
                .cloned()
            {
                "done".clone_into(&mut row.outcome);
                self.save_step(&walk.run.run_id, &mut row).await?;
                walk.rows.insert(row.name.clone(), row);
            }
        }
        Ok(flow)
    }

    async fn walk_kind(
        &self,
        walk: &mut Walk<'_>,
        step: &Spec,
        name: &str,
        prefix: &str,
        vars: &mut Map<String, Value>,
    ) -> Result<Flow, Error> {
        match &step.kind {
            Kind::Group(inner) => self.walk_list(walk, inner, prefix, vars).await,
            Kind::Parallel(branches) => {
                let mut all = Flow::Done(Value::Null);
                let mut after = vars.clone();
                for branch in branches {
                    let mut own = vars.clone();
                    let flow = Box::pin(self.walk_step(walk, branch, prefix, &mut own)).await?;
                    let mut made = Vec::new();
                    ids(std::slice::from_ref(branch), &mut made);
                    for id in made {
                        if let Some(value) = own.get("steps").and_then(|s| s.get(&id)) {
                            bind(&mut after, &id, value.clone());
                        }
                    }
                    all = join(all, flow);
                }
                *vars = after;
                Ok(all)
            }
            Kind::Each {
                items,
                item,
                max_parallel,
                steps,
            } => {
                let items = match items.eval(vars) {
                    Value::Array(items) => items,
                    Value::Null => Vec::new(),
                    _ => return Ok(paused(name, "`each` needs a list.")),
                };
                let mut outputs = Vec::new();
                let mut all = Flow::Done(Value::Null);
                let mut open = 0;
                for (index, value) in items.iter().enumerate() {
                    if open >= *max_parallel {
                        break;
                    }
                    let mut own = vars.clone();
                    own.insert(item.clone(), value.clone());
                    own.insert("index".to_owned(), Value::from(index));
                    let place = format!("{name}[{index}].");
                    match self.walk_list(walk, steps, &place, &mut own).await? {
                        Flow::Done(output) => outputs.push(output),
                        flow @ Flow::Blocked(_) => {
                            open += 1;
                            all = join(all, flow);
                        }
                        other => return Ok(other),
                    }
                }
                if !matches!(all, Flow::Done(_)) {
                    return Ok(all);
                }
                let outputs = Value::Array(outputs);
                bind(
                    vars,
                    &step.id,
                    json!({ "output": outputs, "outcome": "done" }),
                );
                Ok(Flow::Done(outputs))
            }
            Kind::Repeat { max, until, steps } => {
                let mut last = Value::Null;
                for attempt in 0..*max {
                    let mut own = vars.clone();
                    own.insert("attempt".to_owned(), Value::from(attempt + 1));
                    let place = format!("{name}[{attempt}].");
                    match self.walk_list(walk, steps, &place, &mut own).await? {
                        Flow::Done(output) => last = output,
                        other => return Ok(other),
                    }
                    if until
                        .as_ref()
                        .is_some_and(|u| expr::truthy(&expr::eval(u, &own)))
                    {
                        break;
                    }
                }
                bind(vars, &step.id, json!({ "output": last, "outcome": "done" }));
                Ok(Flow::Done(last))
            }
            Kind::Stop(reason) => Ok(Flow::Stopped(expr::text(&reason.eval(vars)))),
            Kind::Skip(reason) => Ok(Flow::Skipped(expr::text(&reason.eval(vars)))),
            _ => {
                let flow = self.walk_leaf(walk, step, name, vars).await?;
                if let Some(row) = walk.rows.get(name)
                    && !row.open()
                {
                    bind(vars, &step.id, bound(row));
                }
                Ok(flow)
            }
        }
    }

    async fn keep(&self, walk: &mut Walk<'_>, mut row: Step) -> Result<(), Error> {
        self.save_step(&walk.run.run_id, &mut row).await?;
        walk.rows.insert(row.name.clone(), row);
        Ok(())
    }

    /// A step with a row of its own.
    async fn walk_leaf(
        &self,
        walk: &mut Walk<'_>,
        step: &Spec,
        name: &str,
        vars: &Map<String, Value>,
    ) -> Result<Flow, Error> {
        if let Some(row) = walk.rows.get(name)
            && !row.open()
        {
            if row.status == wire::WorkflowStepStatus::Failed && !step.allow_failure {
                return Ok(Flow::Paused {
                    step: name.to_owned(),
                    reason: row.error.clone().unwrap_or_default(),
                    held: matches!(step.kind, Kind::Agent(_)),
                });
            }
            return Ok(Flow::Done(row.output.clone()));
        }
        let row = walk.rows.get(name).cloned();
        match &step.kind {
            Kind::Run(command) => {
                self.walk_command(walk, name, command, step.allow_failure, row, vars)
                    .await
            }
            Kind::Agent(agent) => self.walk_agent(walk, name, agent, row, vars).await,
            Kind::Ask(_) | Kind::Wait { .. } | Kind::Sleep(_) | Kind::WaitPullRequest { .. } => {
                self.walk_wait(walk, step, name, row, vars).await
            }
            Kind::Invoke { .. } => self.walk_child(walk, step, name, row, vars).await,
            _ => self.walk_action(walk, step, name, vars).await,
        }
    }

    /// `signal`, `cancel`, `withdraw` and `set`: done at once, and only once.
    async fn walk_action(
        &self,
        walk: &mut Walk<'_>,
        step: &Spec,
        name: &str,
        vars: &Map<String, Value>,
    ) -> Result<Flow, Error> {
        let text = |tpl: &Tpl| expr::text(&tpl.eval(vars));
        let outcome: Result<Value, Error> = match &step.kind {
            Kind::Signal { target, value } => {
                let value = value.eval(vars);
                let id = format!("{}/{name}", walk.run.run_id);
                let signal = Signal {
                    id: Some(id),
                    ..Signal::default()
                };
                match target {
                    Target::Run { run, wait } => {
                        let address = Address::Run {
                            run_id: text(run),
                            wait: text(wait),
                        };
                        Box::pin(self.signal_locked(address, value, signal, walk.queue))
                            .await
                            .and_then(|r| {
                                serde_json::to_value(r).map_err(|e| Error::Data(e.to_string()))
                            })
                    }
                    Target::Workflow {
                        workflow,
                        channel,
                        all: false,
                    } => {
                        let address = Address::Channel {
                            workflow: workflow.clone(),
                            channel: text(channel),
                        };
                        Box::pin(self.signal_locked(address, value, signal, walk.queue))
                            .await
                            .and_then(|r| {
                                serde_json::to_value(r).map_err(|e| Error::Data(e.to_string()))
                            })
                    }
                    Target::Workflow {
                        workflow, channel, ..
                    } => {
                        let channel = text(channel);
                        Box::pin(self.signal_all_locked(
                            &channel,
                            Some(workflow),
                            value,
                            walk.queue,
                        ))
                        .await
                        .map(Value::from)
                    }
                }
            }
            Kind::Cancel { run, reason } => {
                let reason = reason.as_ref().and_then(|r| r.text(vars));
                Box::pin(self.cancel_locked(&text(run), reason, walk.queue))
                    .await
                    .map(|()| Value::Null)
            }
            Kind::Withdraw {
                run,
                name: question,
                reason,
            } => {
                let by = format!("{} {}", walk.run.workflow, walk.run.run_id);
                self.withdraw_locked(&text(run), &text(question), &by, &text(reason), walk.queue)
                    .await
                    .map(|withdrawn| Value::from(if withdrawn { "withdrawn" } else { "not_open" }))
            }
            Kind::Set {
                title,
                tags,
                subject,
            } => {
                if let Some(title) = title.as_ref().and_then(|t| t.text(vars)) {
                    walk.run.title = title;
                }
                if let Some(Value::Array(tags)) = tags.as_ref().map(|t| t.eval(vars)) {
                    walk.run.tags = tags.iter().map(expr::text).collect();
                }
                if let Some(subject) = subject.as_ref().and_then(|s| s.text(vars)) {
                    let reference = signals::reference(&subject);
                    walk.run.subject = Some(wire::WorkflowRunSubject {
                        kind: reference.kind.clone(),
                        key: reference.key.clone(),
                        address: reference.address.clone(),
                        title: reference.title.clone(),
                        url: reference.url.clone(),
                    });
                    let run = walk.run.run_id.clone();
                    self.write(move |tx| store::note_reference(tx, &run, None, reference))
                        .await?;
                }
                walk.run.updated_at = self.stamp();
                self.save_run(&walk.run).await.map(|()| Value::Null)
            }
            _ => Ok(Value::Null),
        };
        match outcome {
            Ok(output) => {
                let mut row = Step::new(name, StepKind::Step, State::Done, &self.stamp());
                row.complete("done", output.clone(), &self.stamp());
                self.keep(walk, row).await?;
                Ok(Flow::Done(output))
            }
            Err(error) => Ok(paused(name, error.to_string())),
        }
    }

    /// `ask`, `wait`, `sleep` and `wait_pull_request`: a row that a signal or the clock finishes.
    async fn walk_wait(
        &self,
        walk: &mut Walk<'_>,
        step: &Spec,
        name: &str,
        row: Option<Step>,
        vars: &Map<String, Value>,
    ) -> Result<Flow, Error> {
        let now = self.now().timestamp();
        let due = |timeout: &Option<std::time::Duration>| {
            timeout.map(|t| time::millis(time::after(now, t)))
        };
        let mut row = match row {
            Some(row) => row,
            None => {
                let stamp = time::iso(now);
                let mut row = match &step.kind {
                    Kind::Ask(ask) => {
                        let (state, question) = signals::question(ask, vars);
                        let mut row = Step::new(name, StepKind::Ask, state, &stamp);
                        row.due_at = due(&ask.timeout);
                        row.detail = Some(question.clone());
                        self.notify(
                            &walk.run,
                            RunEventKind::NeedsInput {
                                step: name.to_owned(),
                                question,
                            },
                        );
                        row
                    }
                    Kind::Wait {
                        channel,
                        returns,
                        timeout,
                    } => {
                        let state = State::Wait {
                            returns: returns.clone(),
                        };
                        let mut row = Step::new(name, StepKind::Wait, state, &stamp);
                        row.due_at = due(timeout);
                        row.channel = channel.as_ref().and_then(|c| c.text(vars));
                        row.woke = self.buffered(&walk.run, name, &row).await?;
                        row
                    }
                    Kind::Sleep(length) => {
                        let text = expr::text(&length.eval(vars));
                        let Some(length) = parse_duration(&text) else {
                            return Ok(paused(name, format!("`{text}` is not a duration.")));
                        };
                        let mut row = Step::new(name, StepKind::Sleep, State::Sleep, &stamp);
                        row.due_at = due(&Some(length));
                        row
                    }
                    Kind::WaitPullRequest {
                        pull_request,
                        project,
                        until,
                        timeout,
                    } => {
                        let project = project.as_ref().and_then(|p| p.text(vars));
                        let target = pull_request.eval(vars);
                        let state = match self.pull_request_wait(&target, project, *until).await {
                            Ok(state) => state,
                            Err(reason) => return Ok(paused(name, reason)),
                        };
                        let mut row = Step::new(name, StepKind::Wait, state, &stamp);
                        row.due_at = due(timeout);
                        row
                    }
                    _ => return Ok(Flow::Done(Value::Null)),
                };
                self.save_step(&walk.run.run_id, &mut row).await?;
                walk.rows.insert(name.to_owned(), row.clone());
                row
            }
        };
        let stamp = time::iso(now);
        let asked = matches!(row.state, State::Ask { .. });
        let resolved = |resolution| RunEventKind::InputResolved {
            step: name.to_owned(),
            resolution,
        };
        if let Some(value) = row.woke.take() {
            row.complete("done", value, &stamp);
            self.keep(walk, row.clone()).await?;
            if asked {
                self.notify(&walk.run, resolved("answered"));
            }
            return Ok(Flow::Done(row.output));
        }
        if row.due_at.is_some_and(|due| due <= time::millis(now)) {
            let sleeping = matches!(row.state, State::Sleep);
            row.complete(
                if sleeping { "done" } else { "timeout" },
                Value::Null,
                &stamp,
            );
            if !sleeping {
                row.detail = Some("timed out".to_owned());
            }
            self.keep(walk, row).await?;
            if asked {
                self.notify(&walk.run, resolved("expired"));
            }
            return Ok(Flow::Done(Value::Null));
        }
        Ok(Flow::Blocked(Some(match row.state {
            State::Sleep => format!("sleep {name}"),
            _ => name.to_owned(),
        })))
    }

    async fn walk_child(
        &self,
        walk: &mut Walk<'_>,
        step: &Spec,
        name: &str,
        row: Option<Step>,
        vars: &Map<String, Value>,
    ) -> Result<Flow, Error> {
        let Kind::Invoke {
            workflow,
            input,
            key,
            wait,
        } = &step.kind
        else {
            return Ok(Flow::Done(Value::Null));
        };
        let mut row = match row {
            Some(row) => row,
            None => {
                let start = Start {
                    key: key
                        .as_ref()
                        .and_then(|k| k.text(vars))
                        .or_else(|| Some(format!("{}/{name}", walk.run.run_id))),
                    version: None,
                    parent: wait.then(|| (walk.run.run_id.clone(), name.to_owned())),
                };
                let input = input.eval(vars);
                let started = Box::pin(self.start_locked(workflow, input, start, walk.queue)).await;
                let child = match started {
                    Ok(child) => child,
                    Err(error) => return Ok(paused(name, error.to_string())),
                };
                let state = State::Child {
                    run_id: child.clone(),
                };
                let mut row = Step::new(name, StepKind::Step, state, &self.stamp());
                if !*wait {
                    row.complete("done", Value::String(child), &self.stamp());
                }
                self.save_step(&walk.run.run_id, &mut row).await?;
                walk.rows.insert(name.to_owned(), row.clone());
                row
            }
        };
        if !row.open() {
            return Ok(Flow::Done(row.output));
        }
        let State::Child { run_id } = row.state.clone() else {
            return Ok(Flow::Done(Value::Null));
        };
        let found = self
            .read(move |c| {
                Ok((
                    store::run(c, &run_id)?,
                    store::result(c, &run_id).ok().flatten(),
                ))
            })
            .await?;
        match found {
            (Some(child), result)
                if child.ended() && child.ending.is_none() || child.status == Status::Cancelled =>
            {
                let outcome = serde_json::to_value(child.status)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_owned))
                    .unwrap_or_default();
                row.complete(&outcome, result.unwrap_or_default(), &self.stamp());
                row.error.clone_from(&child.detail);
            }
            (Some(_), _) => return Ok(Flow::Blocked(Some(name.to_owned()))),
            // Only a skipped run is ever deleted.
            (None, _) => row.complete("skipped", Value::Null, &self.stamp()),
        }
        let output = row.output.clone();
        self.keep(walk, row).await?;
        Ok(Flow::Done(output))
    }
}

/// A result as lists show it: whole when small, else one line of it.
fn preview(result: &Value) -> Value {
    let text = result.to_string();
    if text.len() <= PREVIEW_BYTES {
        return result.clone();
    }
    let (label, value) = match result {
        Value::Object(map) => map
            .iter()
            .next()
            .map_or((String::new(), result), |(k, v)| (format!("{k}: "), v)),
        other => (String::new(), other),
    };
    let line = format!("{label}{}", expr::text(value));
    let mut line: String = line
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(PREVIEW_CHARS)
        .collect();
    line.push('…');
    Value::String(line)
}

/// Deletes the oldest skipped runs of a workflow past the number kept.
fn prune_skipped(
    tx: &vanish_db::rusqlite::Transaction<'_>,
    workflow: &str,
    kept: u64,
) -> Result<(), Error> {
    let old = store::strings(
        tx,
        "SELECT run_id FROM workflow_runs
         WHERE workflow = ?1 AND status = 'skipped' AND parent_run_id IS NULL
         ORDER BY started_at DESC, rowid DESC LIMIT -1 OFFSET ?2",
        (workflow, i64::try_from(kept).unwrap_or(i64::MAX)),
    )?;
    for run_id in old {
        // The key stays taken, so the same trigger does not start it again.
        tx.prepare_cached(
            "INSERT OR IGNORE INTO workflow_pruned_keys (workflow, key)
             SELECT workflow, key FROM workflow_runs WHERE run_id = ?1",
        )?
        .execute([&run_id])?;
        store::delete_run(tx, &run_id)?;
    }
    Ok(())
}
