//! Sign-in, sign-out and status, all done by the user's `claude` program in the account's
//! folder. The pasted code goes to the program's stdin and nowhere else. Replaces
//! `ClaudeAuth.ts`.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

use crate::account::Account;
use crate::host::hide_console;
use crate::translate::strip_ansi;

const STATUS_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_STDOUT: u64 = 64 * 1024;
const MAX_URL: usize = 16_384;
const MAX_CODE: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignInMethod {
    ClaudeAi,
    Console,
    Sso,
}

/// Where the user's browser is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Browser {
    /// On this machine: the program may open it, and can then finish without a pasted code.
    Here,
    /// Elsewhere: the program only prints its link.
    Elsewhere,
}

#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    #[error("Could not start Claude Code sign-in.")]
    Spawn(#[source] std::io::Error),
    #[error("Claude Code stopped before it showed a sign-in link.")]
    NoLink,
    #[error("Paste the code that claude.ai shows, then try again.")]
    BadCode,
    #[error("A code was already sent. Start sign-in again to retry.")]
    CodeSent,
    #[error("Claude Code could not finish sign-in. Start sign-in again.")]
    Failed,
    #[error("Claude Code did not report a signed-in account. Start sign-in again.")]
    NotSignedIn,
    #[error("Could not sign out of Claude Code.")]
    SignOut,
}

fn command(executable: &Path, account: &Account, args: &[&str], cwd: &Path) -> Command {
    let mut command = Command::new(executable);
    command
        .args(args)
        .current_dir(cwd)
        .env_clear()
        .envs(account.environment())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        // Dropping a sign-in or a timed-out check must not leave the program running.
        .kill_on_drop(true);
    hide_console(&mut command);
    command
}

/// Runs a short `claude auth` command; `None` when it cannot run or takes too long.
async fn run(executable: &Path, account: &Account, args: &[&str]) -> Option<(bool, Vec<u8>)> {
    let home = crate::account::expand_home("~");
    let mut command = command(executable, account, args, &home);
    command.stdin(Stdio::null());
    let work = async {
        let mut child = command.spawn().ok()?;
        let mut stdout = child.stdout.take()?;
        let mut kept = Vec::new();
        (&mut stdout)
            .take(MAX_STDOUT)
            .read_to_end(&mut kept)
            .await
            .ok()?;
        tokio::io::copy(&mut stdout, &mut tokio::io::sink())
            .await
            .ok()?;
        let status = child.wait().await.ok()?;
        Some((status.success(), kept))
    };
    tokio::time::timeout(STATUS_TIMEOUT, work)
        .await
        .ok()
        .flatten()
}

/// Whether `claude auth status` reports the account signed in.
pub async fn is_signed_in(executable: &Path, account: &Account) -> bool {
    let Some((true, stdout)) = run(executable, account, &["auth", "status", "--json"]).await else {
        return false;
    };
    serde_json::from_slice::<serde_json::Value>(&stdout)
        .is_ok_and(|status| status["loggedIn"] == true)
}

/// Runs `claude auth logout`.
///
/// # Errors
///
/// When the program fails or does not finish.
pub async fn sign_out(executable: &Path, account: &Account) -> Result<(), AuthError> {
    match run(executable, account, &["auth", "logout"]).await {
        Some((true, _)) => Ok(()),
        _ => Err(AuthError::SignOut),
    }
}

fn is_sign_in_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#', '\\']).next().unwrap_or_default();
    let host = authority
        .split(':')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    url.len() <= MAX_URL
        && !authority.contains('@')
        && ["claude.ai", "claude.com", "anthropic.com"]
            .iter()
            .any(|domain| {
                host.strip_suffix(domain)
                    .is_some_and(|sub| sub.is_empty() || sub.ends_with('.'))
            })
}

fn sign_in_url(line: &str) -> Option<String> {
    let line = strip_ansi(line);
    line.split_whitespace().find_map(|word| {
        let url = &word[word.find("https://")?..];
        let url = url.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', '>', ']', '"', '\'']);
        is_sign_in_url(url).then(|| url.to_owned())
    })
}

/// A running `claude auth login`. Dropping it stops the program.
#[derive(Debug)]
pub struct SignIn {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: Option<BufReader<ChildStdout>>,
    url: String,
    sent: bool,
}

/// Starts `claude auth login` and waits for the link it prints.
///
/// Show the link and take a code while selecting against [`SignIn::exited`]: a sign-in made in
/// this machine's browser ends the program by itself, the others need the pasted code. Call
/// [`SignIn::finish`] either way.
///
/// # Errors
///
/// When the program cannot start or stops without printing a link.
pub async fn sign_in(
    executable: &Path,
    account: &Account,
    method: SignInMethod,
    browser: Browser,
) -> Result<SignIn, AuthError> {
    let flag = match method {
        SignInMethod::ClaudeAi => "--claudeai",
        SignInMethod::Console => "--console",
        SignInMethod::Sso => "--sso",
    };
    let mut command = command(
        executable,
        account,
        &["auth", "login", flag],
        &std::env::temp_dir(),
    );
    command.stdin(Stdio::piped());
    if browser == Browser::Elsewhere {
        // The CLI reads this as "no browser" and only prints its link.
        command.env("BROWSER", "true");
    }
    let mut child = command.spawn().map_err(AuthError::Spawn)?;
    let stdin = child.stdin.take();
    let mut stdout = BufReader::new(child.stdout.take().ok_or(AuthError::NoLink)?);
    let mut line = Vec::new();
    let url = loop {
        line.clear();
        let read = (&mut stdout)
            .take(MAX_STDOUT)
            .read_until(b'\n', &mut line)
            .await;
        if !matches!(read, Ok(n) if n > 0) {
            return Err(AuthError::NoLink);
        }
        if let Some(url) = sign_in_url(&String::from_utf8_lossy(&line)) {
            break url;
        }
    };
    Ok(SignIn {
        child,
        stdin,
        stdout: Some(stdout),
        url,
        sent: false,
    })
}

impl SignIn {
    #[must_use]
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Sends the code the sign-in page showed.
    ///
    /// # Errors
    ///
    /// When the code is not a code, one was sent already or the program is gone.
    pub async fn submit(&mut self, code: &str) -> Result<(), AuthError> {
        let code = code.trim();
        if code.is_empty() || code.len() > MAX_CODE || code.chars().any(char::is_whitespace) {
            return Err(AuthError::BadCode);
        }
        if std::mem::replace(&mut self.sent, true) {
            return Err(AuthError::CodeSent);
        }
        // Signed in through the browser meanwhile: nothing waits for the code.
        if matches!(self.child.try_wait(), Ok(Some(_))) {
            return Ok(());
        }
        // Stdin stays open: the program may read a closed one as a cancel.
        let stdin = self.stdin.as_mut().ok_or(AuthError::Failed)?;
        let line = format!("{code}\n");
        stdin
            .write_all(line.as_bytes())
            .await
            .map_err(|_| AuthError::Failed)?;
        stdin.flush().await.map_err(|_| AuthError::Failed)
    }

    async fn drain_and_wait(&mut self) -> std::io::Result<std::process::ExitStatus> {
        if let Some(stdout) = &mut self.stdout {
            // Unread output would fill the pipe and stall the program.
            tokio::io::copy(stdout, &mut tokio::io::sink()).await?;
        }
        self.child.wait().await
    }

    /// Resolves once the program has exited. Cancel safe.
    pub async fn exited(&mut self) {
        // What went wrong, if anything, is `finish`'s to report.
        let _ = self.drain_and_wait().await;
    }

    /// Waits for the program to finish and checks that the account is now signed in.
    ///
    /// # Errors
    ///
    /// When the program fails or the account is still signed out.
    pub async fn finish(mut self, executable: &Path, account: &Account) -> Result<(), AuthError> {
        let status = self.drain_and_wait().await.map_err(|_| AuthError::Failed)?;
        if !status.success() {
            return Err(AuthError::Failed);
        }
        if is_signed_in(executable, account).await {
            Ok(())
        } else {
            Err(AuthError::NotSignedIn)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_anthropic_https_links_are_sign_in_links() {
        assert_eq!(
            sign_in_url("\x1b[1mVisit: https://claude.ai/oauth/authorize?x=1\x1b[0m.").as_deref(),
            Some("https://claude.ai/oauth/authorize?x=1")
        );
        for bad in [
            "http://claude.ai/a",
            "https://evilclaude.ai/a",
            "https://claude.ai.evil.com/a",
            "https://u@claude.ai/",
        ] {
            assert_eq!(sign_in_url(bad), None, "{bad}");
        }
    }
}
