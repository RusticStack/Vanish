//! The machine a saved server points at. These are the shapes of `DesktopSshEnvironmentTarget` and
//! `DesktopDiscoveredSshHost` (contracts `ipc.ts`), which vanish-contracts does not have.

use std::fmt;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshTarget {
    /// What is given to `ssh`: a `Host` alias of the config, or a host name.
    pub alias: String,
    pub hostname: String,
    pub username: Option<String>,
    pub port: Option<u16>,
    /// The WSL distribution `alias` of this computer, reached through `wsl.exe` instead.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub wsl: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HostSource {
    SshConfig,
    KnownHosts,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredHost {
    #[serde(flatten)]
    pub target: SshTarget,
    pub source: HostSource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum TargetError {
    #[error("SSH host or alias is required.")]
    HostRequired,
    #[error("SSH port must be between 1 and 65535.")]
    InvalidPort,
}

impl SshTarget {
    /// A target typed by hand: `host` may carry `user@` and `:port`, or be an `ssh://` address.
    ///
    /// # Errors
    /// If there is no host, or the port is not a port.
    pub fn parse(host: &str, username: &str, port: &str) -> Result<Self, TargetError> {
        let raw = host.trim();
        if raw.is_empty() {
            return Err(TargetError::HostRequired);
        }
        let uri = raw
            .get(..6)
            .filter(|scheme| scheme.eq_ignore_ascii_case("ssh://"))
            .map(|_| raw[6..].strip_suffix('/').unwrap_or(&raw[6..]));
        let mut hostname = uri.unwrap_or(raw);
        let mut username = Some(username.trim())
            .filter(|name| !name.is_empty())
            .map(str::to_owned);
        if let Some(at) = hostname.rfind('@').filter(|at| *at > 0) {
            let inline = hostname[..at].trim();
            hostname = hostname[at + 1..].trim();
            if username.is_none() && !inline.is_empty() {
                username = Some(match uri {
                    Some(_) => percent_decode(inline),
                    None => inline.to_owned(),
                });
            }
        }

        let mut number: Option<&str> = None;
        if let Some(rest) = hostname.strip_prefix('[')
            && let Some((inside, after)) = rest.split_once(']')
            && !inside.is_empty()
            && (after.is_empty() || after.strip_prefix(':').is_some_and(is_digits))
        {
            hostname = inside.trim();
            number = after.strip_prefix(':');
        } else if let Some((name, after)) = hostname.split_once(':')
            && is_digits(after)
        {
            hostname = name.trim();
            number = Some(after);
        }

        let typed = port.trim();
        if !typed.is_empty() {
            number = Some(typed);
        }
        if hostname.is_empty() {
            return Err(TargetError::HostRequired);
        }
        let port = match number {
            None => None,
            Some(text) => Some(
                text.parse::<u16>()
                    .ok()
                    .filter(|port| *port > 0 && is_digits(text))
                    .ok_or(TargetError::InvalidPort)?,
            ),
        };
        Ok(Self {
            alias: hostname.to_owned(),
            hostname: hostname.to_owned(),
            username,
            port,
            wsl: false,
        })
    }

    /// A WSL distribution of this computer, as its default user.
    #[must_use]
    pub fn distribution(name: &str) -> Self {
        Self {
            alias: name.to_owned(),
            hostname: name.to_owned(),
            username: None,
            port: None,
            wsl: true,
        }
    }

    pub(crate) fn program(&self) -> &'static str {
        if self.wsl { "wsl.exe" } else { "ssh" }
    }

    /// The name `ssh` is given: the alias, so its config applies.
    #[must_use]
    pub fn host(&self) -> &str {
        match self.alias.trim() {
            "" => self.hostname.trim(),
            alias => alias,
        }
    }

    /// `user@host` as `ssh` takes it.
    #[must_use]
    pub fn destination(&self) -> String {
        match self.username.as_deref().filter(|name| !name.is_empty()) {
            Some(user) => format!("{user}@{}", self.host()),
            None => self.host().to_owned(),
        }
    }

    /// Which saved server this is.
    #[must_use]
    pub fn key(&self) -> String {
        format!(
            "{}{}\0{}\0{}",
            if self.wsl { "wsl\0" } else { "" },
            self.host(),
            self.username.as_deref().unwrap_or_default(),
            self.port.map(|port| port.to_string()).unwrap_or_default()
        )
    }
}

impl fmt::Display for SshTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(user) = self.username.as_deref().filter(|name| !name.is_empty()) {
            write!(f, "{user}@")?;
        }
        match self.port {
            Some(port) if self.hostname.contains(':') => write!(f, "[{}]:{port}", self.hostname),
            Some(port) => write!(f, "{}:{port}", self.hostname),
            None => f.write_str(&self.hostname),
        }
    }
}

fn is_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// `decodeURIComponent`, keeping the text as it is when it does not decode.
fn percent_decode(text: &str) -> String {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&first, tail)) = rest.split_first() {
        if first != b'%' {
            bytes.push(first);
            rest = tail;
            continue;
        }
        let hex = tail
            .get(..2)
            .filter(|hex| hex.iter().all(u8::is_ascii_hexdigit))
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        let Some(byte) = hex else {
            return text.to_owned();
        };
        bytes.push(byte);
        rest = &tail[2..];
    }
    String::from_utf8(bytes).unwrap_or_else(|_| text.to_owned())
}
