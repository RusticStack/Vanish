//! Why something on an SSH server failed, with the text shown to the person.

use std::io;

use crate::target::SshTarget;
use crate::wsl;

/// Failed output kept in a message; the cause is usually at the end.
const MAX_MESSAGE_BYTES: usize = 4_000;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SshError {
    #[error("{0}")]
    InvalidInput(String),
    #[error("The ssh program was not found. Install the OpenSSH client and try again.")]
    ClientMissing,
    #[error("{0}")]
    HostKeyUnknown(String),
    #[error("{0}")]
    HostKeyChanged(String),
    /// The server refused every key and password.
    #[error("{0}")]
    AuthFailed(String),
    /// The user's agent could not sign; a password would not help.
    #[error("{0}")]
    AgentFailed(String),
    #[error("SSH authentication cancelled for {0}.")]
    AuthCancelled(String),
    #[error("SSH authentication timed out for {0}.")]
    AuthTimedOut(String),
    #[error("{0}")]
    UnknownHost(String),
    #[error("{0}")]
    Unreachable(String),
    #[error("{0}")]
    BadConfig(String),
    /// Any other failure of `ssh` itself, such as a lost connection.
    #[error("{0}")]
    Connection(String),
    #[error("{0}")]
    TimedOut(String),
    #[error("{0}")]
    UnsupportedPlatform(String),
    #[error("{0}")]
    MissingServerBinary(String),
    /// A file or port on this PC.
    #[error("{0}")]
    Local(String),
    /// A step on the other machine failed.
    #[error("{0}")]
    Remote(String),
    /// The SSH server does not let the tunnel reach Vanish's server.
    #[error("{0}")]
    ForwardingRefused(String),
    /// The tunnel is up but the server does not answer through it.
    #[error("{0}")]
    Tunnel(String),
}

impl SshError {
    /// Whether trying again without the person doing something is pointless.
    #[must_use]
    pub fn is_permanent(&self) -> bool {
        matches!(
            self,
            Self::InvalidInput(_)
                | Self::ClientMissing
                | Self::HostKeyUnknown(_)
                | Self::HostKeyChanged(_)
                | Self::AuthFailed(_)
                | Self::AgentFailed(_)
                | Self::AuthCancelled(_)
                | Self::AuthTimedOut(_)
                | Self::BadConfig(_)
                | Self::UnsupportedPlatform(_)
                | Self::MissingServerBinary(_)
                | Self::ForwardingRefused(_)
        )
    }

    pub(crate) fn spawn(target: &SshTarget, error: &io::Error) -> Self {
        if error.kind() == io::ErrorKind::NotFound && !target.wsl {
            Self::ClientMissing
        } else {
            Self::Local(format!("Failed to start {}: {error}", target.program()))
        }
    }

    pub(crate) fn local(what: &str, error: &io::Error) -> Self {
        Self::Local(format!("{what}: {error}"))
    }
}

/// The error for an `ssh` or `wsl.exe` run that ended with `code`. 255 is `ssh`'s own; any other code is the
/// remote command's.
pub(crate) fn classify(
    target: &SshTarget,
    code: Option<i32>,
    stdout: &str,
    stderr: &str,
) -> SshError {
    if target.wsl {
        return wsl::failure(target, code, stdout, stderr);
    }
    let destination = target.destination();
    let exit = code.map_or_else(|| "unknown".to_owned(), |code| code.to_string());
    let message = || {
        let text = match (stderr.trim(), stdout.trim()) {
            ("", "") => return format!("SSH command failed for {destination} (exit {exit})."),
            ("", stdout) => stdout,
            (stderr, _) => stderr,
        };
        tail(text)
    };
    if code.is_some_and(|code| code != 255) {
        return SshError::Remote(message());
    }
    if stderr.contains("Host key verification failed") {
        let changed = stderr.contains("REMOTE HOST IDENTIFICATION HAS CHANGED");
        let text = host_key_message(target, stderr, changed, cfg!(windows));
        return if changed {
            SshError::HostKeyChanged(text)
        } else {
            SshError::HostKeyUnknown(text)
        };
    }
    let lower = stderr.to_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|needle| lower.contains(needle));
    if agent_signing_failed(stderr) {
        SshError::AgentFailed(message())
    } else if is_auth_failure(&lower) {
        SshError::AuthFailed(message())
    } else if has(&["could not resolve hostname"]) {
        SshError::UnknownHost(message())
    } else if has(&[
        "connection refused",
        "connection timed out",
        "operation timed out",
        "no route to host",
        "network is unreachable",
    ]) {
        SshError::Unreachable(message())
    } else if has(&["bad configuration option", "bad owner or permissions"]) {
        SshError::BadConfig(message())
    } else {
        SshError::Connection(message())
    }
}

pub(crate) fn is_auth_failure(lower: &str) -> bool {
    const METHODS: [&str; 5] = [
        "publickey",
        "password",
        "keyboard-interactive",
        "hostbased",
        "gssapi-with-mic",
    ];
    let denied = lower
        .match_indices("permission denied (")
        .any(|(at, found)| {
            let rest = &lower[at + found.len()..];
            METHODS.iter().any(|method| rest.starts_with(method)) && rest.contains(')')
        });
    denied
        || lower.contains("authentication failed")
        || lower.contains("too many authentication failures")
}

pub(crate) fn agent_signing_failed(stderr: &str) -> bool {
    stderr.lines().any(|line| {
        let Some((_, rest)) = line.split_once("sign_and_send_pubkey: signing failed") else {
            return false;
        };
        (rest.starts_with(" for ") && rest.contains(" from agent:"))
            || rest.starts_with(": agent refused operation")
            || rest.starts_with(": communication with agent failed")
    })
}

/// `ssh` prints this for unknown and changed host keys when it cannot ask. Host key questions are
/// never answered here, so the person checks the fingerprint in a terminal.
pub(crate) fn host_key_message(
    target: &SshTarget,
    stderr: &str,
    changed: bool,
    windows: bool,
) -> String {
    let destination = target.destination();
    let mut command = vec!["ssh".to_owned()];
    if let Some(port) = target.port {
        command.extend(["-p".to_owned(), port.to_string()]);
    }
    if destination.starts_with('-') {
        command.push("--".to_owned());
    }
    command.push(destination.clone());
    let command = command
        .iter()
        .map(|arg| terminal_arg(arg, windows))
        .collect::<Vec<_>>()
        .join(" ");
    let guidance = if changed {
        format!(
            "The host key for {destination} has changed since it was trusted. Only if you expect this change, remove the old key with the `ssh-keygen -R` command in the output below, run `{command}` in a terminal, check that the new host key fingerprint is the one you expect, then try again."
        )
    } else {
        format!(
            "SSH could not verify the host key for {destination}. Run `{command}` in a terminal, check that the host key fingerprint is the one you expect, then try again."
        )
    };
    format!("{guidance}\n\n{}", stderr.trim())
}

/// cmd.exe and PowerShell read double quotes, not POSIX single quotes.
fn terminal_arg(value: &str, windows: bool) -> String {
    let safe = !value.is_empty()
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c));
    if safe {
        value.to_owned()
    } else if windows {
        format!("\"{value}\"")
    } else {
        format!("'{}'", value.replace('\'', "'\\''"))
    }
}

/// The end of `text`, marked when cut.
pub(crate) fn tail(text: &str) -> String {
    if text.len() <= MAX_MESSAGE_BYTES {
        return text.to_owned();
    }
    let mut start = text.len() - MAX_MESSAGE_BYTES;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    format!("[truncated]\n{}", &text[start..])
}
