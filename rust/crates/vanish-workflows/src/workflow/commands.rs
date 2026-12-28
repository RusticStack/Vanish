//! `run` steps: one command each, in the background, its outcome written when it ends.

use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Map, Value};
use tokio::sync::oneshot;
use vanish_contracts as wire;
use vanish_terminal::process::{self, RunError, RunInput};
use wire::WorkflowRunStatus as Status;
use wire::WorkflowStepKind as StepKind;

use super::def::{Command, CommandLine, Shell};
use super::drive::{Flow, Walk, paused};
use super::store::{self, State, Step};
use super::{Error, Queue, RunningCommand, Workflows};
use crate::expr;
use crate::host::HostFuture;
use crate::time;

const MAX_OUTPUT: usize = 4 * 1024 * 1024;
const ERROR_TAIL: usize = 1_000;
const END_STEP: &str = "@end";
/// A cancelled run keeps trying to give back what it took.
const CANCELLED_END_DELAYS: [Duration; 4] = [
    Duration::from_secs(5 * 60),
    Duration::from_secs(20 * 60),
    Duration::from_secs(80 * 60),
    Duration::from_secs(5 * 3600),
];

fn shell_command(shell: Option<Shell>, line: String) -> (String, Vec<String>, bool) {
    let shell = shell.unwrap_or(if cfg!(windows) { Shell::Cmd } else { Shell::Sh });
    match shell {
        Shell::Cmd => ("cmd.exe".to_owned(), vec![line], true),
        Shell::Sh => {
            let sh = if cfg!(windows) { "sh" } else { "/bin/sh" };
            (sh.to_owned(), vec!["-c".to_owned(), line], false)
        }
        Shell::PowerShell | Shell::Pwsh => {
            let program = if shell == Shell::Pwsh {
                "pwsh"
            } else {
                "powershell"
            };
            let args = ["-NoProfile", "-NonInteractive", "-Command"];
            let mut args: Vec<String> = args.map(str::to_owned).into();
            args.push(line);
            (program.to_owned(), args, false)
        }
    }
}

/// The last of a failed command's complaint, which is where the reason usually is.
fn tail(text: &str) -> &str {
    let text = text.trim();
    let mut start = text.len().saturating_sub(ERROR_TAIL);
    while !text.is_char_boundary(start) {
        start += 1;
    }
    text.get(start..).unwrap_or_default()
}

fn outcome(result: Result<process::RunOutput, RunError>, json: bool) -> Result<Value, String> {
    let output = result.map_err(|error| match std::error::Error::source(&error) {
        Some(source) => format!("{error}: {source}"),
        None => error.to_string(),
    })?;
    if output.code != Some(0) {
        let code = output
            .code
            .map_or_else(|| "a signal".to_owned(), |c| format!("code {c}"));
        let said = if output.stderr.trim().is_empty() {
            tail(&output.stdout)
        } else {
            tail(&output.stderr)
        };
        return Err(if said.is_empty() {
            format!("The command exited with {code}.")
        } else {
            format!("The command exited with {code}: {said}")
        });
    }
    if json {
        serde_json::from_str(&output.stdout).map_err(|e| format!("The output is not JSON: {e}"))
    } else {
        Ok(Value::String(output.stdout.trim().to_owned()))
    }
}

/// Where a command's outcome goes.
struct Done {
    workflows: Workflows,
    run_id: String,
    step: String,
    policy: (u32, Duration, bool),
    allow_failure: bool,
}

impl Done {
    /// Boxed: recording an outcome drives the run, which may start the next command.
    fn record(self, result: Result<Value, String>) -> HostFuture<'static, ()> {
        Box::pin(async move {
            let done = self
                .workflows
                .command_done(
                    &self.run_id,
                    &self.step,
                    result,
                    self.policy,
                    self.allow_failure,
                )
                .await;
            if let Err(error) = done {
                tracing::warn!(%error, run = self.run_id, step = self.step, "could not record a command");
            }
        })
    }
}

impl Workflows {
    pub(super) async fn walk_command(
        &self,
        walk: &mut Walk<'_>,
        name: &str,
        command: &Command,
        allow_failure: bool,
        row: Option<Step>,
        vars: &Map<String, Value>,
    ) -> Result<Flow, Error> {
        let mut row = match row {
            Some(row) => row,
            None => {
                let mut row = Step::new(name, StepKind::Step, State::Command, &self.stamp());
                self.save_step(&walk.run.run_id, &mut row).await?;
                walk.rows.insert(name.to_owned(), row.clone());
                row
            }
        };
        let key = (walk.run.run_id.clone(), name.to_owned());
        let waiting = row.due_at.is_some_and(|due| due > self.now_ms());
        if waiting || self.memory().commands.contains_key(&key) {
            return Ok(Flow::Blocked(None));
        }
        let input = match self.command_input(command, vars).await {
            Ok(input) => input,
            Err(reason) => return Ok(paused(name, reason)),
        };
        if row.due_at.take().is_some() {
            row.detail = None;
            self.save_step(&walk.run.run_id, &mut row).await?;
            walk.rows.insert(name.to_owned(), row);
        }
        let (workflows, json) = (self.clone(), command.json);
        let policy = (
            command.retry_times,
            command.retry_delay,
            command.exponential,
        );
        let mut memory = self.memory();
        if memory.closed {
            return Ok(Flow::Blocked(None));
        }
        let (run_id, step) = key.clone();
        let done = Done {
            workflows,
            run_id,
            step,
            policy,
            allow_failure,
        };
        let (stop, mut stopped) = oneshot::channel();
        let task = tokio::spawn(async move {
            if stopped.try_recv().is_ok() {
                return;
            }
            let result = process::run_until(input, stopped).await;
            if !matches!(result, Err(RunError::Cancelled)) {
                done.record(outcome(result, json)).await;
            }
        });
        memory.commands.insert(key, RunningCommand { stop, task });
        Ok(Flow::Blocked(None))
    }

    async fn command_input(
        &self,
        command: &Command,
        vars: &Map<String, Value>,
    ) -> Result<RunInput, String> {
        let text = |tpl: &super::def::Tpl| expr::text(&tpl.eval(vars));
        let cwd = match (&command.cwd, &command.project) {
            (Some(cwd), _) => PathBuf::from(text(cwd)),
            (None, Some(project)) => {
                let reference = text(project);
                match self.inner.host.project(&reference).await {
                    Ok(Some(project)) => project.root,
                    Ok(None) => return Err(format!("There is no project {reference}.")),
                    Err(error) => return Err(error.to_string()),
                }
            }
            // Beside the workflow files, where their scripts are.
            (None, None) => self.folder(),
        };
        let (program, args, shell) = match &command.line {
            CommandLine::Shell(line) => shell_command(command.shell, line.clone()),
            CommandLine::Argv(items) => {
                let mut items = items.iter().map(text);
                let program = items.next().unwrap_or_default();
                (program, items.collect(), false)
            }
        };
        Ok(RunInput {
            command: program,
            args,
            shell,
            cwd: Some(cwd),
            timeout: command.timeout,
            env: command
                .env
                .iter()
                .map(|(name, value)| (name.clone(), Some(text(value))))
                .collect(),
            max_output_bytes: MAX_OUTPUT,
            ..RunInput::default()
        })
    }

    async fn command_done(
        &self,
        run_id: &str,
        name: &str,
        result: Result<Value, String>,
        (retry_times, retry_delay, exponential): (u32, Duration, bool),
        allow_failure: bool,
    ) -> Result<(), Error> {
        let _gate = self.inner.gate.lock().await;
        self.memory()
            .commands
            .remove(&(run_id.to_owned(), name.to_owned()));
        let (id, step) = (run_id.to_owned(), name.to_owned());
        let found = self
            .read(move |c| Ok((store::run(c, &id)?, store::step(c, &id, &step)?)))
            .await?;
        let (Some(run), Some(mut row)) = found else {
            return Ok(());
        };
        if !row.open() {
            return Ok(());
        }
        let stamp = self.stamp();
        match result {
            Ok(output) => row.complete("done", output, &stamp),
            Err(error) => {
                let cleanup = name == END_STEP && run.status == Status::Cancelled;
                let next = if cleanup {
                    CANCELLED_END_DELAYS.get(row.attempts as usize - 1).copied()
                } else if name == END_STEP {
                    (row.attempts <= 3).then(|| Duration::from_secs(2) * (1 << (row.attempts - 1)))
                } else {
                    let doubled = 1u32 << (row.attempts - 1).min(20);
                    let factor = if exponential { doubled } else { 1 };
                    (row.attempts <= retry_times).then(|| retry_delay.saturating_mul(factor))
                };
                match next {
                    Some(delay) => {
                        row.attempts += 1;
                        row.due_at = Some(time::millis(time::after(self.now().timestamp(), delay)));
                        row.detail = Some(super::cut(&error));
                    }
                    None => {
                        row.fail(&super::cut(&error), &stamp);
                        // The run goes on, and reads the failure from the step.
                        if allow_failure {
                            row.detail = None;
                        }
                    }
                }
            }
        }
        self.save_step(run_id, &mut row).await?;
        self.pump(Queue::from([run_id.to_owned()])).await;
        Ok(())
    }
}
