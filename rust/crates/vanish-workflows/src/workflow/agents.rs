//! `agent` steps: a turn in a thread, watched until it ends.

use std::time::Duration;

use serde_json::{Map, Value};
use vanish_contracts as wire;
use wire::WorkflowStepKind as StepKind;

use super::def::{Agent, Tpl};
use super::drive::{Flow, Walk, paused};
use super::store::{self, State, Step};
use super::{Error, Queue, RunningAgent, Workflows, signals, stops};
use crate::expr;
use crate::host::{
    AgentEnd, AgentLaunch, AgentOrigin, AgentStart, AgentTurn, HostError, HostFuture,
};
use crate::schema;
use crate::time;

const CORRECTIONS: u32 = 2;
const NO_RESULT: &str = "Your turn ended without an accepted result. Do not redo the work: call \
    `vanish_submit_output` now with the result of what you did.";
const SAID_CHARS: usize = 2_000;

fn misfit(problem: &str) -> String {
    format!(
        "The result you submitted does not fit: {problem}\nDo not redo the work: call \
         `vanish_submit_output` again with a corrected result."
    )
}

struct Job {
    run_id: String,
    step: String,
    start: AgentStart,
    recovering_launch: bool,
    timeout: Option<Duration>,
    quiet: Option<Duration>,
}

pub(super) fn start_key(run_id: &str, step: &str, round: u32, correction: u32) -> String {
    let base = format!("{run_id}/{step}/{round}");
    match correction {
        0 => base,
        n => format!("{base}/correct/{n}"),
    }
}

impl Job {
    fn launch(
        &self,
        round: u32,
        correction: u32,
        thread: Option<&str>,
        computer: Option<&str>,
    ) -> AgentLaunch {
        let (environment, thread_id) = if correction == 0 {
            (self.start.environment.clone(), self.start.thread_id.clone())
        } else {
            (
                computer.map(str::to_owned),
                thread.and_then(|id| wire::ThreadId::new(id).ok()),
            )
        };
        AgentLaunch {
            key: start_key(&self.run_id, &self.step, round, correction),
            environment,
            thread_id,
        }
    }
}

/// Boxed: following a turn drives the run, which may follow the next.
fn followed(workflows: Workflows, job: Job) -> HostFuture<'static, ()> {
    Box::pin(async move {
        if let Err(error) = workflows.follow_agent(&job).await {
            tracing::warn!(%error, run = job.run_id, "could not follow an agent's turn");
        }
    })
}

/// What to do after a turn.
enum Next {
    Stop,
    Again,
}

fn request(agent: &Agent, default_title: String, vars: &Map<String, Value>) -> AgentStart {
    let value = |tpl: &Option<Tpl>| tpl.as_ref().map(|t| t.eval(vars)).filter(|v| !v.is_null());
    let text = |tpl: &Option<Tpl>| tpl.as_ref().and_then(|t| t.text(vars));
    AgentStart {
        key: String::new(),
        title: text(&agent.title).unwrap_or(default_title),
        brief: expr::text(&agent.brief.eval(vars)),
        thread_id: text(&agent.thread).and_then(|t| wire::ThreadId::new(t).ok()),
        project: text(&agent.project),
        environment: text(&agent.environment),
        model: value(&agent.model),
        workspace: value(&agent.workspace),
        runtime_mode: text(&agent.runtime_mode),
        interaction_mode: text(&agent.interaction_mode),
        returns: agent.returns.clone(),
        origin: None,
        cancelled: Default::default(),
    }
}

impl Workflows {
    pub(super) async fn walk_agent(
        &self,
        walk: &mut Walk<'_>,
        name: &str,
        agent: &Agent,
        row: Option<Step>,
        vars: &Map<String, Value>,
    ) -> Result<Flow, Error> {
        let waiting = Flow::Blocked(Some(format!("agent {name}")));
        let key = (walk.run.run_id.clone(), name.to_owned());
        if self.memory().agents.contains_key(&key) {
            return Ok(waiting);
        }
        if row.is_none()
            && agent
                .thread
                .as_ref()
                .is_some_and(|t| t.text(vars).is_none())
        {
            return Ok(paused(name, "There is no thread to continue."));
        }
        let mut start = request(agent, format!("{}: {name}", walk.run.workflow), vars);
        start.origin = Some(AgentOrigin {
            run_id: key.0.clone(),
            workflow: walk.run.workflow.clone(),
            step: key.1.clone(),
        });
        let mut job = Job {
            run_id: key.0.clone(),
            step: key.1.clone(),
            start,
            recovering_launch: false,
            timeout: agent.timeout,
            quiet: agent.quiet,
        };
        let mut row = row.unwrap_or_else(|| {
            let state = State::Agent {
                round: 0,
                correction: 0,
                launch: None,
                turn: None,
                brief: None,
                deadline: None,
            };
            Step::new(name, StepKind::Agent, state, &self.stamp())
        });
        if let State::Agent {
            round,
            correction,
            launch,
            turn: None,
            ..
        } = &mut row.state
        {
            if launch.is_some() {
                job.recovering_launch = true;
            } else {
                *launch = Some(job.launch(
                    *round,
                    *correction,
                    row.thread_id.as_deref(),
                    row.environment_id.as_deref(),
                ));
                self.save_step(&job.run_id, &mut row).await?;
                walk.rows.insert(name.to_owned(), row);
            }
        }
        let mut memory = self.memory();
        if memory.closed {
            return Ok(waiting);
        }
        let cancelled = job.start.cancelled.clone();
        let task = tokio::spawn(followed(self.clone(), job)).abort_handle();
        memory.agents.insert(key, RunningAgent { task, cancelled });
        Ok(waiting)
    }

    async fn agent_row(&self, job: &Job) -> Result<Option<Step>, Error> {
        let (run_id, step) = (job.run_id.clone(), job.step.clone());
        self.read(move |c| {
            let live = store::run(c, &run_id)?.is_some_and(|r| !r.ended());
            Ok(store::step(c, &run_id, &step)?.filter(|s| live && s.open()))
        })
        .await
    }

    /// Ends the step and drives the run on.
    async fn finish_agent(
        &self,
        job: &Job,
        mut row: Step,
        outcome: Result<Value, String>,
        needs_stop: bool,
    ) -> Result<(), Error> {
        let stamp = self.stamp();
        match outcome {
            Ok(output) => row.complete("done", output, &stamp),
            Err(problem) => row.fail(&super::cut(&problem), &stamp),
        }
        let run_id = job.run_id.clone();
        let stop = self
            .write(move |tx| {
                store::save_step(tx, &run_id, &mut row)?;
                if needs_stop {
                    stops::request(tx, &run_id, &row)
                } else {
                    Ok(None)
                }
            })
            .await?;
        self.memory()
            .agents
            .remove(&(job.run_id.clone(), job.step.clone()));
        if let Some(stop) = stop {
            self.stop_agent(stop, None);
        }
        self.changed();
        self.pump(Queue::from([job.run_id.clone()])).await;
        Ok(())
    }

    async fn follow_agent(&self, job: &Job) -> Result<(), Error> {
        let mut recovering_launch = job.recovering_launch;
        loop {
            // The step's state says which turn this is; a restart carries on from it.
            let Some(mut row) = self.agent_row(job).await? else {
                return Ok(());
            };
            let State::Agent {
                round,
                correction,
                launch,
                turn,
                brief,
                deadline,
            } = row.state.clone()
            else {
                return Ok(());
            };
            let (turn, deadline) = match turn {
                Some(turn) => (turn, deadline),
                None => {
                    let Some(launch) = launch else {
                        return Err(Error::Data(
                            "The agent's destination is missing.".to_owned(),
                        ));
                    };
                    let mut start = job.start.clone();
                    start.key.clone_from(&launch.key);
                    start.thread_id.clone_from(&launch.thread_id);
                    start.environment.clone_from(&launch.environment);
                    if let Some(correction) = &brief {
                        start.brief.clone_from(correction);
                        (start.project, start.model) = (None, None);
                        start.workspace = None;
                        (start.runtime_mode, start.interaction_mode) = (None, None);
                    }
                    let started = self.inner.host.start_agent(start).await;
                    let _gate = self.inner.gate.lock().await;
                    let Some(current) = self.agent_row(job).await? else {
                        self.memory()
                            .agents
                            .remove(&(job.run_id.clone(), job.step.clone()));
                        if let Ok(turn) = started {
                            self.launch_answered(launch, turn).await?;
                        }
                        return Ok(());
                    };
                    row = current;
                    let turn = match started {
                        Ok(turn) => turn,
                        Err(error) => {
                            let problem = format!("the agent could not be started: {error}");
                            let uncertain =
                                recovering_launch || matches!(error, HostError::Unconfirmed(_));
                            return self.finish_agent(job, row, Err(problem), uncertain).await;
                        }
                    };
                    let deadline = job
                        .timeout
                        .map(|t| time::millis(time::after(self.now().timestamp(), t)));
                    row.thread_id = Some(turn.thread_id.clone());
                    row.environment_id.clone_from(&turn.environment_id);
                    row.state = State::Agent {
                        round,
                        correction,
                        launch: None,
                        turn: Some(turn.clone()),
                        brief,
                        deadline,
                    };
                    self.save_step(&job.run_id, &mut row).await?;
                    self.note_thread(&job.run_id, &job.step, &turn).await?;
                    (turn, deadline)
                }
            };
            recovering_launch = false;
            let end = self.inner.host.agent_end(&turn, job.quiet);
            let end = match deadline {
                Some(deadline) => {
                    let left = u64::try_from(deadline - self.now_ms()).unwrap_or(0);
                    tokio::time::timeout(Duration::from_millis(left), end)
                        .await
                        .ok()
                }
                None => Some(end.await),
            };
            let interrupted = match end {
                Some(AgentEnd::Completed { .. } | AgentEnd::Stopped(_)) => Ok(()),
                _ => self.inner.host.interrupt_agent(&turn).await,
            };
            let _gate = self.inner.gate.lock().await;
            let Some(row) = self.agent_row(job).await? else {
                return Ok(());
            };
            match self.after_turn(job, row, end, interrupted.is_ok()).await? {
                Next::Stop => return Ok(()),
                Next::Again => {}
            }
        }
    }

    async fn after_turn(
        &self,
        job: &Job,
        mut row: Step,
        end: Option<AgentEnd>,
        stopped: bool,
    ) -> Result<Next, Error> {
        let State::Agent {
            round, correction, ..
        } = row.state.clone()
        else {
            return Ok(Next::Stop);
        };
        let again = |row: &Step, round, correction, brief| State::Agent {
            round,
            correction,
            launch: Some(job.launch(
                round,
                correction,
                row.thread_id.as_deref(),
                row.environment_id.as_deref(),
            )),
            turn: None,
            brief,
            deadline: None,
        };
        let outcome = match end {
            None => {
                let limit = crate::time::format_duration(job.timeout.unwrap_or_default());
                let mut problem = format!("it was not done after {limit}");
                if !stopped {
                    problem.push_str(", and its turn could not be stopped");
                }
                Err(problem)
            }
            Some(AgentEnd::Stopped(detail)) => {
                Err(format!("the agent's turn was stopped: {detail}"))
            }
            Some(AgentEnd::Failed(detail)) => {
                if round == 0 && stopped {
                    // Once more, on a thread of its own.
                    row.thread_id = None;
                    row.state = again(&row, 1, 0, None);
                    self.save_step(&job.run_id, &mut row).await?;
                    return Ok(Next::Again);
                }
                Err(format!("the agent's turn was cut short: {detail}"))
            }
            Some(AgentEnd::Completed { output, reply }) => {
                row.said = Some(reply.chars().take(SAID_CHARS).collect())
                    .filter(|s: &String| !s.is_empty());
                let checked = match (&job.start.returns, output) {
                    (None, _) => Ok(Value::String(reply)),
                    (Some(_), None) => Err((
                        NO_RESULT.to_owned(),
                        "the agent did not return a result: its turn ended with none accepted"
                            .to_owned(),
                    )),
                    (Some(returns), Some(output)) => match schema::validate(returns, &output) {
                        Ok(()) => Ok(output),
                        Err(why) => Err((
                            misfit(&why),
                            format!("the agent's result did not fit: {why}"),
                        )),
                    },
                };
                match checked {
                    Err((ask, _)) if correction < CORRECTIONS => {
                        row.state = again(&row, round, correction + 1, Some(ask));
                        self.save_step(&job.run_id, &mut row).await?;
                        return Ok(Next::Again);
                    }
                    other => other.map_err(|(_, problem)| problem),
                }
            }
        };
        self.finish_agent(job, row, outcome, !stopped).await?;
        Ok(Next::Stop)
    }

    async fn note_thread(&self, run_id: &str, step: &str, turn: &AgentTurn) -> Result<(), Error> {
        let reference = signals::thread_reference(&turn.thread_id, turn.environment_id.as_deref());
        let (run_id, step) = (run_id.to_owned(), step.to_owned());
        self.write(move |tx| store::note_reference(tx, &run_id, Some(&step), reference))
            .await
    }
}
