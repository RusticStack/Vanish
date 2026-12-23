//! Password and passphrase questions of `ssh`, passed on to the person.
//!
//! `ssh` runs `SSH_ASKPASS` with its question as the argument. That program (see [`run_if_requested`])
//! sends the question over a loopback socket to the process that started `ssh`, which asks the person
//! and sends the answer back. Nothing is written to disk.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot};
use tokio::time::Instant;
use zeroize::Zeroizing;

use crate::error::SshError;
use crate::target::SshTarget;

pub(crate) const ENV: &str = "VANISH_SSH_ASKPASS";
const MAX_QUESTION_BYTES: u64 = 16 * 1024;

/// How questions reach the person.
#[derive(Debug, Clone)]
pub struct Askpass {
    /// An executable whose `main` starts with [`run_if_requested`].
    pub program: PathBuf,
    pub prompts: mpsc::Sender<PasswordPrompt>,
}

/// One question from `ssh`. Dropping it cancels the connection attempt.
#[derive(Debug)]
pub struct PasswordPrompt {
    pub destination: String,
    pub username: Option<String>,
    /// The question as `ssh` words it, such as `Enter passphrase for key '...':`.
    pub prompt: String,
    /// 2 or more: the last answer to this question was wrong.
    pub attempt: u32,
    reply: oneshot::Sender<Zeroizing<String>>,
}

impl PasswordPrompt {
    pub fn answer(self, secret: String) {
        // A question nobody waits for any more has no use for its answer.
        let _ = self.reply.send(Zeroizing::new(secret));
    }

    /// Resolves once the answer is no longer wanted, so the question can be taken down.
    pub async fn abandoned(&mut self) {
        self.reply.closed().await;
    }
}

/// The helper's side. Call first in `main`; when `ssh` started this process to ask a question, it
/// is answered here and the returned code is what `main` must end with.
#[must_use]
pub fn run_if_requested() -> Option<ExitCode> {
    let channel = std::env::var(ENV).ok()?;
    // A notice, such as "touch your security key", wants no answer.
    if std::env::var("SSH_ASKPASS_PROMPT").is_ok_and(|kind| kind == "none") {
        return Some(ExitCode::SUCCESS);
    }
    let question = std::env::args_os()
        .nth(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .unwrap_or_default();
    Some(match ask(&channel, &question) {
        Some(answer) => {
            let mut out = std::io::stdout();
            match writeln!(out, "{}", answer.as_str()).and_then(|()| out.flush()) {
                Ok(()) => ExitCode::SUCCESS,
                Err(_) => ExitCode::FAILURE,
            }
        }
        None => ExitCode::FAILURE,
    })
}

fn ask(channel: &str, question: &str) -> Option<Zeroizing<String>> {
    let (address, token) = channel.split_once(' ')?;
    let mut stream = TcpStream::connect(address).ok()?;
    write!(stream, "{token}\n{question}").ok()?;
    stream.shutdown(Shutdown::Write).ok()?;
    let mut reply = Zeroizing::new(String::new());
    stream.read_to_string(&mut reply).ok()?;
    reply
        .strip_prefix('+')
        .map(|answer| Zeroizing::new(answer.to_owned()))
}

/// Whether an answer still holds at the next connection. A one-time code does not: sent again it
/// would fail, and count against the account.
fn reusable(question: &str) -> bool {
    let question = question.to_lowercase();
    (question.contains("password") || question.contains("passphrase"))
        && !question.contains("one-time")
        && !question.contains("one time")
}

/// Passwords and passphrases the person gave, kept in memory while a server is in use so a
/// reconnect does not ask.
#[derive(Debug, Clone, Default)]
pub(crate) struct Secrets(Arc<Mutex<HashMap<String, Zeroizing<String>>>>);

impl Secrets {
    fn map(&self) -> std::sync::MutexGuard<'_, HashMap<String, Zeroizing<String>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn clear(&self) {
        self.map().clear();
    }
}

/// Time spent waiting for the person, which does not count against a command's deadline.
#[derive(Debug, Clone, Default)]
pub(crate) struct Waited(Arc<Mutex<(Duration, Option<Instant>)>>);

impl Waited {
    fn set(&self, waiting: bool) {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        match (waiting, state.1) {
            (true, None) => state.1 = Some(Instant::now()),
            (false, Some(since)) => *state = (state.0 + since.elapsed(), None),
            _ => {}
        }
    }

    /// Resolves `limit` after `start`, not counting waits for the person.
    pub(crate) async fn deadline(&self, start: Instant, limit: Duration) {
        loop {
            let (spent, asking) = *self.0.lock().unwrap_or_else(PoisonError::into_inner);
            let end = start + limit + spent;
            let now = Instant::now();
            if asking.is_none() && now >= end {
                return;
            }
            let again = if asking.is_some() {
                now + Duration::from_secs(1)
            } else {
                end
            };
            tokio::time::sleep_until(again).await;
        }
    }
}

/// The asking side of one `ssh` run.
#[derive(Debug)]
pub(crate) struct Broker {
    listener: TcpListener,
    token: String,
    prompts: mpsc::Sender<PasswordPrompt>,
    secrets: Secrets,
    destination: String,
    username: Option<String>,
    asked: HashMap<String, u32>,
    timeout: Duration,
    pub(crate) waited: Waited,
}

impl Broker {
    pub(crate) async fn new(
        target: &SshTarget,
        prompts: mpsc::Sender<PasswordPrompt>,
        secrets: Secrets,
        timeout: Duration,
    ) -> Result<Self, SshError> {
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .map_err(|error| SshError::local("Failed to prepare SSH authentication", &error))?;
        Ok(Self {
            listener,
            token: uuid::Uuid::new_v4().simple().to_string(),
            prompts,
            secrets,
            destination: target.host().to_owned(),
            username: target.username.clone(),
            asked: HashMap::new(),
            timeout,
            waited: Waited::default(),
        })
    }

    /// The value of [`ENV`] for the `ssh` process.
    pub(crate) fn channel(&self) -> Result<String, SshError> {
        let address = self
            .listener
            .local_addr()
            .map_err(|error| SshError::local("Failed to prepare SSH authentication", &error))?;
        Ok(format!("{address} {}", self.token))
    }

    /// Answers questions until the person refuses one, which is the error returned.
    pub(crate) async fn serve(&mut self) -> SshError {
        loop {
            let Ok((mut stream, _)) = self.listener.accept().await else {
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            };
            let mut text = String::new();
            let mut limited = (&mut stream).take(MAX_QUESTION_BYTES);
            let read = limited.read_to_string(&mut text);
            if !matches!(
                tokio::time::timeout(Duration::from_secs(5), read).await,
                Ok(Ok(_))
            ) {
                continue;
            }
            let Some((token, question)) = text.split_once('\n') else {
                continue;
            };
            // Host key questions are never answered: the person checks them in a terminal.
            if token != self.token || question.contains("(yes/no") {
                continue;
            }
            match self.answer(question).await {
                Ok(answer) => {
                    let mut reply = Zeroizing::new(String::from("+"));
                    reply.push_str(&answer);
                    // A helper that went away means ssh stopped waiting.
                    let _ = stream.write_all(reply.as_bytes()).await;
                    let _ = stream.shutdown().await;
                }
                Err(error) => return error,
            }
        }
    }

    async fn answer(&mut self, question: &str) -> Result<Zeroizing<String>, SshError> {
        let times = self.asked.entry(question.to_owned()).or_default();
        *times += 1;
        let attempt = *times;
        if attempt == 1 {
            let remembered = self.secrets.map().get(question).cloned();
            if let Some(answer) = remembered {
                return Ok(answer);
            }
        } else {
            self.secrets.map().remove(question);
        }

        let cancelled = || SshError::AuthCancelled(self.destination.clone());
        let (reply, answer) = oneshot::channel();
        let prompt = PasswordPrompt {
            destination: self.destination.clone(),
            username: self.username.clone(),
            prompt: question.to_owned(),
            attempt,
            reply,
        };
        self.waited.set(true);
        let answered = tokio::time::timeout(self.timeout, async {
            self.prompts.send(prompt).await.ok()?;
            answer.await.ok()
        })
        .await;
        self.waited.set(false);
        let answer = answered
            .map_err(|_| SshError::AuthTimedOut(self.destination.clone()))?
            .ok_or_else(cancelled)?;
        if reusable(question) {
            self.secrets
                .map()
                .insert(question.to_owned(), answer.clone());
        }
        Ok(answer)
    }
}

#[cfg(test)]
mod tests {
    use super::reusable;

    #[test]
    fn only_passwords_and_passphrases_are_kept() {
        for kept in [
            "julius@devbox's password: ",
            "(julius@devbox) Password: ",
            "Enter passphrase for key '/home/julius/.ssh/id_ed25519': ",
        ] {
            assert!(reusable(kept), "{kept}");
        }
        for asked_again in [
            "(julius@devbox) Verification code: ",
            "Passcode or option (1-3): ",
            "One-time password (OATH) for `julius': ",
            "Enter PIN for ED25519-SK key /home/julius/.ssh/id_sk: ",
        ] {
            assert!(!reusable(asked_again), "{asked_again}");
        }
    }
}
