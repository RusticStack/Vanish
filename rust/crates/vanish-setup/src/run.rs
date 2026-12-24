//! Runs a project's script in a terminal of its thread.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::task::AbortHandle;
use tokio_util::sync::CancellationToken;
use vanish_contracts::{OrchestrationV2LinkOrigin, ProjectScript};
use vanish_terminal::types::{CloseInput, OpenInput, SessionInput, WriteInput};
use vanish_terminal::{HostFuture, Subscription, TerminalError, TerminalManager};

use crate::output::{Finished, LineSink, Readiness, Watch};
use crate::project::{is_fenced, runtime_env, settle_script, setup_script, terminal_input};
use crate::random_hex;
use crate::shell::{CompletionShell, script_env, sentinel, wrap};

/// A shell with an empty prompt never prints one.
const PROMPT_WAIT: Duration = Duration::from_secs(1);

/// Asked right before the command is typed, after every wait.
pub type MayWrite = Arc<dyn Fn() -> Pin<Box<dyn Future<Output = bool> + Send>> + Send + Sync>;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Trigger {
    #[default]
    Setup,
    Settle,
}

/// Wants to know how the script ends, and optionally what it prints.
#[derive(Clone, Default)]
pub struct Observe {
    pub on_line: Option<LineSink>,
}

pub struct Run<'a> {
    pub thread_id: &'a str,
    /// Of the thread. A thread whose origin cannot be read must not run anything.
    pub link_origin: Option<&'a OrchestrationV2LinkOrigin>,
    pub project_root: &'a str,
    /// Of the project, from [`resolve_scripts`](crate::resolve_scripts).
    pub scripts: &'a [ProjectScript],
    pub worktree: &'a str,
    pub trigger: Trigger,
    pub may_write: Option<MayWrite>,
    pub observe: Option<Observe>,
}

#[derive(Debug, thiserror::Error)]
pub enum SetupError {
    #[error(
        "Project setup script operation 'openTerminal' failed for thread '{thread_id}' in \
         '{worktree}'."
    )]
    OpenTerminal {
        thread_id: String,
        worktree: String,
        source: TerminalError,
    },
    #[error("Project script completion is not supported in cmd.exe. Install PowerShell and retry.")]
    UnsupportedShell { shell: String },
    #[error("No random numbers: {0}")]
    Random(#[from] getrandom::Error),
}

pub enum Outcome {
    NoScript,
    /// The thread was started from outside with less than full access.
    SkippedForLink,
    Started(Box<Started>),
}

pub struct Started {
    pub script_id: String,
    pub script_name: String,
    pub script_command: String,
    pub terminal_id: String,
    pub cwd: String,
    /// The agent need not wait for the script.
    pub is_async: bool,
    /// With [`Run::observe`].
    pub completion: Option<Completion>,
    pub command_written: CommandWritten,
}

/// Whether the command reached the shell, which can follow a question at startup.
#[derive(Clone)]
pub struct CommandWritten(watch::Receiver<Option<bool>>);

impl CommandWritten {
    /// False if it never does.
    pub async fn wait(mut self) -> bool {
        self.0
            .wait_for(Option::is_some)
            .await
            .is_ok_and(|written| *written == Some(true))
    }
}

/// Listens to the terminal while a command is typed and while somebody waits for its end.
struct Listening {
    watch: Arc<Watch>,
    _subscription: Subscription,
}

/// The end of a script. Dropped unused, it lets the script run on.
pub struct Completion {
    terminals: TerminalManager,
    listening: Arc<Listening>,
    writer: AbortHandle,
    thread_id: String,
    terminal_id: String,
    pid: Option<u32>,
    trigger: Trigger,
}

/// Ends the script when nobody waits for it any more.
struct Abandoned {
    terminals: TerminalManager,
    writer: AbortHandle,
    close: Option<CloseInput>,
    runtime: Handle,
}

impl Abandoned {
    fn take(&mut self) -> Option<CloseInput> {
        self.writer.abort();
        self.close.take()
    }
}

impl Drop for Abandoned {
    fn drop(&mut self) {
        if let Some(close) = self.close.take() {
            self.writer.abort();
            let terminals = self.terminals.clone();
            self.runtime
                .spawn(async move { terminals.close(close).await });
        }
    }
}

impl Completion {
    fn close_input(&self) -> Option<CloseInput> {
        // Only this shell: another run may have replaced it.
        self.pid.map(|pid| CloseInput {
            thread_id: self.thread_id.clone(),
            terminal_id: Some(self.terminal_id.clone()),
            delete_history: false,
            expected_pid: Some(pid),
        })
    }

    /// Waits for the script to end; after a success its terminal is closed. When `stop` is
    /// cancelled the terminal is closed at once and the answer is `None`; dropping the future
    /// closes it too, without waiting.
    pub async fn wait(self, stop: &CancellationToken) -> Option<Finished> {
        let mut abandoned = Abandoned {
            terminals: self.terminals.clone(),
            writer: self.writer.clone(),
            close: self.close_input(),
            runtime: Handle::current(),
        };
        let watch = &self.listening.watch;
        let ended = async {
            let finished = watch.finished().await;
            // Closing before the prompt is redrawn would take that for activity and keep the
            // idle shell.
            let _ = tokio::time::timeout(PROMPT_WAIT, watch.prompt_returned()).await;
            finished
        };
        let finished = tokio::select! {
            biased;
            () = stop.cancelled() => None,
            finished = ended => Some(finished),
        };
        let Some(finished) = finished else {
            if let Some(close) = abandoned.take() {
                self.terminals.close(close).await;
            }
            return None;
        };
        abandoned.close = None;
        if finished.exit_code == Some(0)
            && let Some(close) = self.close_input()
        {
            match self.trigger {
                // Nothing closes a settle shell later, so a prompt hook still running (a Git
                // prompt) must not leave it holding the settled worktree.
                Trigger::Settle => self.terminals.close(close).await,
                Trigger::Setup => {
                    self.terminals
                        .close_idle(&self.thread_id, Some(&self.terminal_id), self.pid)
                        .await;
                }
            }
        }
        Some(finished)
    }
}

/// What is typed, and how.
struct Command {
    session: SessionInput,
    line: String,
    shell: Option<CompletionShell>,
    pid: Option<u32>,
    may_write: Option<MayWrite>,
}

async fn write_command(
    terminals: &TerminalManager,
    watch: &Watch,
    command: Command,
) -> Result<bool, TerminalError> {
    // PowerShell and cmd do not tell when their line editor reads.
    let ready = match command.shell {
        None | Some(CompletionShell::PowerShell) => Readiness::Ready,
        Some(_) => {
            let ready = watch.shell_ready().await;
            if ready == Readiness::Ready {
                watch.expect_line_editor();
            }
            ready
        }
    };
    if ready == Readiness::Exited {
        return Ok(false);
    }
    let data = if ready == Readiness::Ready && command.shell == Some(CompletionShell::Posix) {
        // A line editor takes the whole line as one paste, so its plugins (zsh-autopair) cannot
        // rewrite typed keys.
        let pasted = command.line.replace('\r', "\n");
        format!("\x1b[200~ {pasted}\x1b[201~\r")
    } else {
        terminal_input(&command.line)
    };
    let input = WriteInput {
        thread_id: command.session.thread_id,
        terminal_id: command.session.terminal_id,
        data,
        // A shell that exited before this would otherwise drop the command without an error.
        expected_pid: command.pid,
        ..WriteInput::default()
    };
    let Some(may_write) = command.may_write else {
        terminals.write(input, None).await?;
        return Ok(true);
    };
    let check = || -> HostFuture<'_, bool> { may_write() };
    let written = terminals.write_authorized(input, &check).await?;
    if !written {
        watch.abandon(true);
    }
    Ok(written)
}

/// Runs project scripts. Clones share everything.
#[derive(Clone)]
pub struct SetupScripts {
    terminals: TerminalManager,
    stop: CancellationToken,
}

impl SetupScripts {
    /// `stop` ends commands that still wait for their shell when the server stops.
    #[must_use]
    pub fn new(terminals: TerminalManager, stop: CancellationToken) -> Self {
        Self { terminals, stop }
    }

    /// Opens a terminal for the project's script and has the command typed. Answers once the
    /// terminal is there, so callers can show it while a question at startup waits.
    ///
    /// # Errors
    /// If the terminal cannot be opened, or its shell cannot report the end of a script that is
    /// observed.
    pub async fn run_for_thread(&self, run: Run<'_>) -> Result<Outcome, SetupError> {
        if run.link_origin.is_some_and(is_fenced) {
            return Ok(Outcome::SkippedForLink);
        }
        let script = match run.trigger {
            Trigger::Setup => setup_script(run.scripts),
            Trigger::Settle => settle_script(run.scripts),
        };
        let Some(script) = script else {
            return Ok(Outcome::NoScript);
        };
        let terminal_id = match run.trigger {
            Trigger::Setup => format!("setup-{}", script.id),
            // An earlier settle shell may still run a program; do not type into it.
            Trigger::Settle => format!("settle-{}-{}", script.id, &random_hex()?[..8]),
        };
        if run.trigger == Trigger::Setup {
            // A surviving setup shell may still hold a deleted folder.
            self.terminals
                .close(CloseInput {
                    thread_id: run.thread_id.to_owned(),
                    terminal_id: Some(terminal_id.clone()),
                    ..CloseInput::default()
                })
                .await;
        }
        let sentinel = match &run.observe {
            Some(_) => Some(sentinel(&random_hex()?)),
            None => None,
        };
        let on_line = run.observe.and_then(|observe| observe.on_line);
        let watch = Arc::new(Watch::new(sentinel.clone(), on_line));
        // Before the terminal opens, so nothing it says is missed.
        let listening = Arc::new(Listening {
            _subscription: self.terminals.subscribe({
                let watch = Arc::clone(&watch);
                let (thread_id, terminal_id) = (run.thread_id.to_owned(), terminal_id.clone());
                move |event| {
                    if event.thread_id == thread_id && event.terminal_id == terminal_id {
                        watch.event(&event.body);
                    }
                }
            }),
            watch,
        });

        let failed = |source| SetupError::OpenTerminal {
            thread_id: run.thread_id.to_owned(),
            worktree: run.worktree.to_owned(),
            source,
        };
        let mut env = environment(run.project_root, run.worktree);
        if let Some(sentinel) = &sentinel {
            env.extend(script_env(&script.command, sentinel));
        }
        let opened = self
            .terminals
            .open_closing_on_cancel(OpenInput {
                thread_id: run.thread_id.to_owned(),
                terminal_id: terminal_id.clone(),
                cwd: run.worktree.to_owned(),
                worktree_path: Some(Some(run.worktree.to_owned())),
                env: Some(env),
                stop_on_settle: Some(script.stop_on_settle.unwrap_or(false)),
                ..OpenInput::default()
            })
            .await
            .map_err(failed)?;
        let session = SessionInput {
            thread_id: run.thread_id.to_owned(),
            terminal_id: terminal_id.clone(),
        };
        let shell = match self.terminals.shell(&session) {
            Ok(shell) => Some(shell),
            Err(TerminalError::NotRunning { .. }) => None,
            Err(error) => return Err(failed(error)),
        };
        let mut pid = None;
        let command = match shell {
            None => {
                listening.watch.abandon(false);
                None
            }
            Some(shell) => {
                pid = opened.pid;
                let kind = CompletionShell::of(&shell);
                let line = match (&sentinel, kind) {
                    (None, _) => script.command.clone(),
                    (Some(sentinel), Some(kind)) => wrap(&script.command, kind, sentinel),
                    (Some(_), None) => {
                        self.terminals
                            .close_idle(run.thread_id, Some(&terminal_id), None)
                            .await;
                        return Err(SetupError::UnsupportedShell { shell });
                    }
                };
                listening.watch.set_echoed(&line);
                Some(Command {
                    session,
                    line,
                    shell: kind,
                    pid,
                    may_write: run.may_write,
                })
            }
        };
        let (writer, command_written) = self.write(Arc::clone(&listening), command);
        let completion = sentinel.is_some().then(|| Completion {
            terminals: self.terminals.clone(),
            listening,
            writer,
            thread_id: run.thread_id.to_owned(),
            terminal_id: terminal_id.clone(),
            pid,
            trigger: run.trigger,
        });
        Ok(Outcome::Started(Box::new(Started {
            script_id: script.id.clone(),
            script_name: script.name.clone(),
            script_command: script.command.clone(),
            terminal_id,
            cwd: run.worktree.to_owned(),
            is_async: script.r#async != Some(false),
            completion,
            command_written,
        })))
    }

    fn write(
        &self,
        listening: Arc<Listening>,
        command: Option<Command>,
    ) -> (AbortHandle, CommandWritten) {
        let (answer, written) = watch::channel(None);
        let (terminals, stop) = (self.terminals.clone(), self.stop.clone());
        let task = tokio::spawn(async move {
            let Some(command) = command else {
                return;
            };
            let terminal_id = command.session.terminal_id.clone();
            let result = tokio::select! {
                () = stop.cancelled() => return,
                result = write_command(&terminals, &listening.watch, command) => result,
            };
            let sent = result.unwrap_or_else(|error| {
                tracing::warn!(%error, terminal_id, "project script command was not written");
                listening.watch.abandon(false);
                false
            });
            answer.send_replace(Some(sent));
        });
        (task.abort_handle(), CommandWritten(written))
    }
}

fn environment(project_root: &str, worktree: &str) -> BTreeMap<String, String> {
    let mut env = runtime_env(project_root, Some(worktree));
    for (name, value) in [
        // Before a client attaches, truecolor probes wait for replies nobody can send.
        ("COLORTERM", ""),
        // Scripts keep the default shell; the preference is for interactive terminals only.
        ("VANISH_TERMINAL_SHELL", ""),
        ("NO_COLOR", "1"),
        ("FORCE_COLOR", "0"),
    ] {
        env.insert(name.to_owned(), value.to_owned());
    }
    env
}
