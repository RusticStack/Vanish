//! Starting a session's shell, taking its output, and ending it.

use std::io;
use std::sync::{Arc, PoisonError, Weak};

use tokio::sync::mpsc;

use super::session::Key;
use super::terminal::Terminal;
use super::{Inner, event};
use crate::env::{self, Shell, SpawnEnv};
use crate::pty::{PtyOutput, PtySignal, PtySpawn, Spawned};
use crate::types::{Env, EventBody, Status};
use crate::utf8::Utf8Decoder;

/// Queued chunks are joined up to this size, so a burst costs few events.
const MAX_JOINED_OUTPUT: usize = 64 * 1024;
const SHELL_OVERRIDE: &str = "VANISH_TERMINAL_SHELL";
const PTY_NAME: &str = if cfg!(windows) { "conpty" } else { "pty" };

struct Start {
    cwd: String,
    cols: u16,
    rows: u16,
    env: Env,
    shells: Vec<Shell>,
}

fn spawn_failed(shell: Option<&str>, adapter: &str, tried: &[Shell]) -> String {
    let mut message = "Failed to spawn PTY process".to_owned();
    if let Some(shell) = shell {
        message.push_str(&format!(" '{shell}'"));
    }
    message.push_str(&format!(" with {adapter}."));
    if !tried.is_empty() {
        let tried: Vec<String> = tried.iter().map(Shell::label).collect();
        message.push_str(&format!(" Tried shells: {}.", tried.join(", ")));
    }
    message
}

impl Inner {
    fn prepare(&self, key: &Key) -> Option<Start> {
        let mut state = self.state();
        let session = state.sessions.get_mut(key)?;
        session.status = Status::Starting;
        session.startup_error = None;
        session.shell = None;
        session.exit_code = None;
        session.exit_signal = None;
        session.has_running_subprocess = false;
        session.child_label = None;
        session.updated_at = super::now();

        let options = &self.options;
        let base = &options.env;
        let configured = session
            .runtime_env
            .as_ref()
            .and_then(|e| e.get(SHELL_OVERRIDE))
            .or_else(|| base.get(SHELL_OVERRIDE));
        let shells = env::shell_candidates(
            configured.map(String::as_str),
            options.shell.as_deref(),
            base,
        );
        let env = env::spawn_env(&SpawnEnv {
            base,
            runtime: session.runtime_env.as_ref(),
            thread_id: &session.thread_id,
            cwd: &session.cwd,
            version: &options.version,
            browser_command: options.browser_command.as_deref(),
        });
        Some(Start {
            cwd: session.cwd.clone(),
            cols: session.cols,
            rows: session.rows,
            env,
            shells,
        })
    }

    async fn spawn_shell(&self, start: &Start, shell: &Shell) -> io::Result<Spawned> {
        #[allow(unused_mut)]
        let mut request = PtySpawn {
            program: shell.program.clone(),
            args: shell.args.clone(),
            cwd: start.cwd.clone().into(),
            cols: start.cols,
            rows: start.rows,
            env: start.env.clone(),
        };
        #[cfg(target_os = "linux")]
        if let Some(scopes) = &self.options.agent_scopes {
            // Looked up first: the wrapper would otherwise start and hide a missing shell.
            let program = crate::process::find_program(
                &request.program,
                &request.env,
                std::path::Path::new(&start.cwd),
            )
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
            let wrapped = scopes
                .wrap(crate::process::WrapInput {
                    command: program.to_string_lossy().into_owned(),
                    args: std::mem::take(&mut request.args),
                    name: "terminal".into(),
                    env: Some(request.env.clone()),
                    survives_restart: true,
                    ..Default::default()
                })
                .await;
            request.program = wrapped.command;
            request.args = wrapped.args;
        }
        self.options.spawner.spawn(request)
    }

    /// The shell that started and its process, or the message to show.
    async fn try_shells(&self, start: &Start) -> Result<(Spawned, String), (String, io::Error)> {
        let mut last = io::Error::from(io::ErrorKind::NotFound);
        for shell in &start.shells {
            match self.spawn_shell(start, shell).await {
                Ok(spawned) => return Ok((spawned, shell.program.clone())),
                Err(error) if error.kind() == io::ErrorKind::NotFound => last = error,
                Err(error) => {
                    let message = spawn_failed(Some(&shell.program), PTY_NAME, &[]);
                    return Err((message, error));
                }
            }
        }
        Err((spawn_failed(None, "terminal-manager", &start.shells), last))
    }

    /// Starts the shell of a session. The caller holds the thread's lock.
    pub(super) async fn start(self: &Arc<Self>, key: &Key) {
        self.stop_process(key);
        let Some(start) = self.prepare(key) else {
            return;
        };
        let spawned = self.try_shells(&start).await;
        let generation = self.next_generation();
        let mut state = self.state();
        let Some(session) = state.sessions.get_mut(key) else {
            drop(state);
            if let Ok((spawned, _)) = spawned {
                self.escalate(Arc::new(Terminal::new(spawned.process)));
            }
            return;
        };
        match spawned {
            Ok((spawned, shell)) => {
                let terminal = Arc::new(Terminal::new(spawned.process));
                session.terminal = Some(Arc::clone(&terminal));
                session.shell = Some(shell);
                session.status = Status::Running;
                let sequence = session.advance();
                session.reset_generation(generation);
                let body = EventBody::Started {
                    snapshot: Box::new(session.snapshot(false)),
                };
                state.publish(event(key, Some(sequence), body));
                drop(state);
                tokio::spawn(pump(
                    Arc::downgrade(self),
                    key.clone(),
                    terminal,
                    spawned.output,
                ));
                self.poll_changed.notify_one();
            }
            Err((message, error)) => {
                tracing::error!(
                    thread_id = %key.0,
                    terminal_id = %key.1,
                    %error,
                    "failed to start terminal"
                );
                session.status = Status::Error;
                session.startup_error = Some(message.clone());
                let sequence = session.advance();
                session.reset_generation(generation);
                self.options.host.terminal_processes(&key.0, &key.1, None);
                self.evict_inactive(&mut state);
                state.publish(event(key, Some(sequence), EventBody::Error { message }));
            }
        }
    }

    /// Ends the session's process, keeping the session. The caller holds the thread's lock.
    pub(super) fn stop_process(&self, key: &Key) {
        let terminal = {
            let mut state = self.state();
            let terminal = state.sessions.get_mut(key).and_then(super::Session::detach);
            if terminal.is_some() {
                self.evict_inactive(&mut state);
            }
            terminal
        };
        let Some(terminal) = terminal else {
            return;
        };
        self.options.host.terminal_processes(&key.0, &key.1, None);
        self.poll_changed.notify_one();
        self.escalate(terminal);
    }

    /// SIGHUP and SIGTERM, then SIGKILL if the shell stays. Windows ends the shell at once.
    pub(super) fn escalate(&self, terminal: Arc<Terminal>) {
        let grace = self.options.kill_grace;
        let task = tokio::spawn(async move {
            let mut exited = terminal.exited.subscribe();
            // Interactive shells ignore SIGTERM but pass SIGHUP to their background jobs,
            // skipping nohup'd and disowned ones.
            if cfg!(unix) {
                let _ = terminal.pty.signal(PtySignal::Hangup);
            }
            if let Err(error) = terminal.pty.signal(PtySignal::Terminate) {
                tracing::warn!(%error, "failed to kill terminal process");
                return;
            }
            if tokio::time::timeout(grace, exited.wait_for(|&e| e))
                .await
                .is_err()
                && let Err(error) = terminal.pty.signal(PtySignal::Kill)
            {
                tracing::warn!(%error, "failed to force-kill terminal process");
            }
        });
        let mut kills = self.kills.lock().unwrap_or_else(PoisonError::into_inner);
        kills.retain(|k| !k.is_finished());
        kills.push(task);
    }

    fn apply_output(&self, key: &Key, terminal: &Arc<Terminal>, data: &str) {
        let limit = self
            .options
            .history_byte_limit
            .min(crate::sanitize::MAX_CLIENT_BUFFER_BYTES);
        let mut state = self.state();
        let Some(session) = state.sessions.get_mut(key) else {
            return;
        };
        if !session.running().is_some_and(|t| Arc::ptr_eq(t, terminal)) {
            return;
        }
        let mut omitted = String::new();
        let visible = crate::sanitize::sanitize(&mut session.pending, data, Some(&mut omitted));
        if !visible.is_empty() {
            session.history.append(&visible);
        }
        session.wake_poll(&self.poll_changed);
        let sequence = session.advance();
        if !omitted.is_empty() {
            session.record_omitted(omitted);
        }
        let output: Arc<str> = Arc::from(data);
        let delta: Arc<str> = match &visible {
            std::borrow::Cow::Borrowed(text) if text.len() == data.len() => Arc::clone(&output),
            text => Arc::from(text.as_ref()),
        };
        session.record_delta(delta, limit);
        let history = (!visible.is_empty()).then(|| Arc::clone(&session.history));
        let body = EventBody::Output { data: output };
        state.publish(event(key, Some(sequence), body));
        if let Some(history) = history {
            self.persist.queue(key, history);
        }
    }

    fn apply_exit(
        &self,
        key: &Key,
        terminal: &Arc<Terminal>,
        exit_code: Option<i32>,
        exit_signal: Option<i32>,
    ) {
        let mut state = self.state();
        let Some(session) = state.sessions.get_mut(key) else {
            return;
        };
        if !session.running().is_some_and(|t| Arc::ptr_eq(t, terminal)) {
            return;
        }
        session.detach();
        self.poll_changed.notify_one();
        session.exit_code = exit_code;
        session.exit_signal = exit_signal;
        let sequence = session.advance();
        self.options.host.terminal_processes(&key.0, &key.1, None);
        let body = EventBody::Exited {
            exit_code,
            exit_signal,
        };
        state.publish(event(key, Some(sequence), body));
        self.evict_inactive(&mut state);
    }
}

async fn pump(
    inner: Weak<Inner>,
    key: Key,
    terminal: Arc<Terminal>,
    mut output: mpsc::Receiver<PtyOutput>,
) {
    let mut decoder = Utf8Decoder::default();
    let mut next = None;
    loop {
        let message = match next.take() {
            Some(message) => message,
            None => match output.recv().await {
                Some(message) => message,
                None => break,
            },
        };
        let Some(inner) = inner.upgrade() else {
            break;
        };
        match message {
            PtyOutput::Data(mut bytes) => {
                while bytes.len() < MAX_JOINED_OUTPUT {
                    match output.try_recv() {
                        Ok(PtyOutput::Data(more)) => bytes.extend_from_slice(&more),
                        Ok(exit) => {
                            next = Some(exit);
                            break;
                        }
                        Err(_) => break,
                    }
                }
                let text = decoder.decode(&bytes);
                if !text.is_empty() {
                    inner.apply_output(&key, &terminal, &text);
                    terminal.output.notify_waiters();
                }
                // Lets viewers and writers run between chunks of a flood.
                tokio::task::consume_budget().await;
            }
            PtyOutput::Exit { code, signal } => {
                let rest = decoder.finish();
                if !rest.is_empty() {
                    inner.apply_output(&key, &terminal, rest);
                }
                terminal.exited.send_replace(true);
                inner.apply_exit(&key, &terminal, code, signal);
                break;
            }
        }
    }
    terminal.exited.send_replace(true);
    terminal.output.notify_waiters();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_spawn_failures_like_the_original() {
        let shells = [Shell::from_command("/bin/nope")];
        assert_eq!(
            spawn_failed(None, "terminal-manager", &shells),
            "Failed to spawn PTY process with terminal-manager. Tried shells: /bin/nope."
        );
    }
}
