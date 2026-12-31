//! What Tailscale says: this PC's address, and whose device is at another one.
//!
//! Both are asked through the documented commands `tailscale status --json` and
//! `tailscale whois --json`, which change nothing.

use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::net::IpAddr;
use std::path::PathBuf;
use std::pin::Pin;
use std::process::Stdio;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use serde::Deserialize;
use tokio::sync::watch;

/// What a command printed.
pub type Run<'a> = Pin<Box<dyn Future<Output = io::Result<String>> + Send + 'a>>;

/// The questions the server asks Tailscale. [`Cli`] is the real one.
pub trait Tailscale: Send + Sync + 'static {
    /// The JSON of `tailscale status --json`.
    fn status(&self) -> Run<'_>;

    /// The JSON of `tailscale whois --json <address>`.
    fn whois(&self, address: IpAddr) -> Run<'_>;

    /// Changes whenever a network address of this PC does.
    fn changes(&self) -> watch::Receiver<()>;
}

/// The installed `tailscale` program, and the operating system's notice of address changes.
pub struct Cli {
    /// Not there when this build may not use it.
    program: Option<PathBuf>,
    changes: watch::Receiver<()>,
}

const COMMAND_TIMEOUT: Duration = Duration::from_secs(5);

impl Cli {
    /// Watches until this process ends. Fails when the operating system will not report address
    /// changes.
    pub fn new() -> Result<Self, netwatcher::Error> {
        let (changed, changes) = watch::channel(());
        let watch = netwatcher::watch_interfaces_with_callback(move |_| {
            // Fails only when nothing listens any more.
            let _ = changed.send(());
        })?;
        // On Linux its drop waits until every program started meanwhile has ended too: they inherit
        // the pipe that tells the watching thread to stop (netwatcher 0.8.0).
        std::mem::forget(watch);
        Ok(Self {
            program: vanish_tailnet::program(),
            changes,
        })
    }

    async fn run(&self, arguments: &[&str]) -> io::Result<String> {
        let program = self.program.as_ref().ok_or(io::ErrorKind::NotFound)?;
        let mut command = tokio::process::Command::new(program);
        command
            .args(arguments)
            .stdin(Stdio::null())
            .kill_on_drop(true);
        // A server without a console would otherwise flash one for every command.
        #[cfg(windows)]
        command.creation_flags(0x0800_0000);
        let output = tokio::time::timeout(COMMAND_TIMEOUT, command.output())
            .await
            .map_err(|_| io::Error::from(io::ErrorKind::TimedOut))??;
        if !output.status.success() {
            let said = String::from_utf8_lossy(&output.stderr);
            return Err(io::Error::other(said.trim().to_owned()));
        }
        String::from_utf8(output.stdout).map_err(io::Error::other)
    }
}

impl Tailscale for Cli {
    fn status(&self) -> Run<'_> {
        Box::pin(self.run(&["status", "--json"]))
    }

    fn whois(&self, address: IpAddr) -> Run<'_> {
        Box::pin(async move { self.run(&["whois", "--json", &address.to_string()]).await })
    }

    fn changes(&self) -> watch::Receiver<()> {
        self.changes.clone()
    }
}

/// This PC as Tailscale knows it. Empty while Tailscale is not running.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Own {
    pub(crate) addresses: Vec<IpAddr>,
    /// What a `Host` header may call this PC.
    pub(crate) names: Vec<String>,
    pub(crate) dns_name: String,
    /// Unknown, or none because this PC is tagged.
    user: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Status {
    backend_state: String,
    #[serde(rename = "Self")]
    this: Option<ThisNode>,
    peer: Option<HashMap<String, vanish_tailnet::computers::Node>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ThisNode {
    #[serde(default, rename = "TailscaleIPs")]
    addresses: Option<Vec<IpAddr>>,
    #[serde(default, rename = "DNSName")]
    dns_name: String,
    #[serde(default)]
    host_name: String,
    #[serde(default, rename = "UserID")]
    user: u64,
    #[serde(default)]
    tags: Option<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct WhoIs {
    node: WhoIsNode,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct WhoIsNode {
    #[serde(default)]
    user: u64,
    /// A tagged device keeps the number of whoever added it but acts as no user.
    #[serde(default)]
    tags: Option<Vec<String>>,
}

impl Own {
    fn parse(json: &str) -> Result<(Self, Vec<IpAddr>), serde_json::Error> {
        let status: Status = serde_json::from_str(json)?;
        let Some(this) = status.this.filter(|_| status.backend_state == "Running") else {
            return Ok((Self::default(), Vec::new()));
        };
        let addresses = this.addresses.unwrap_or_default();
        let mut names: Vec<String> = addresses
            .iter()
            .map(|address| match address {
                IpAddr::V4(address) => address.to_string(),
                IpAddr::V6(address) => format!("[{address}]"),
            })
            .collect();
        let dns_name = this.dns_name.trim_end_matches('.');
        let short = dns_name.split('.').next().unwrap_or_default();
        names.extend(
            [dns_name, short, &this.host_name]
                .into_iter()
                .filter(|name| !name.is_empty())
                .map(str::to_owned),
        );
        let tagged = this.tags.is_some_and(|tags| !tags.is_empty());
        let user = (!tagged && this.user != 0).then_some(this.user);
        let phones =
            vanish_tailnet::computers::phones(user, status.peer.iter().flat_map(HashMap::values));
        Ok((
            Self {
                addresses,
                names,
                dns_name: dns_name.to_owned(),
                user,
            },
            phones,
        ))
    }
}

/// Why a device on the tailnet is not let in. The words are shown to whoever uses it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum Refusal {
    #[error("Tailscale could not say whose device this is, so it cannot connect.")]
    Unknown,
    #[error(
        "The PC running Vanish has no Tailscale user of its own (it may be a tagged device), so no other device can connect to it."
    )]
    NoOwner,
    #[error(
        "This device is tagged in Tailscale, so it belongs to no user. Only your own devices can connect."
    )]
    Tagged,
    #[error(
        "This device belongs to another Tailscale user than the PC running Vanish. Only your own devices can connect."
    )]
    OtherUser,
}

/// How long an answer about a device is used again.
const ANSWERED: Duration = Duration::from_secs(30);
/// How long after Tailscale failed to answer it is not asked about the same address.
const UNANSWERED: Duration = Duration::from_secs(5);
const REMEMBERED: usize = 256;

type Answers = HashMap<IpAddr, (Instant, Result<(), Refusal>)>;

pub(crate) struct Tailnet {
    pub(crate) tailscale: Arc<dyn Tailscale>,
    own: RwLock<Arc<Own>>,
    /// Also makes lookups take turns, so that a crowd cannot start a crowd of programs.
    answers: tokio::sync::Mutex<Answers>,
}

impl Tailnet {
    pub(crate) fn new(tailscale: Arc<dyn Tailscale>) -> Self {
        Self {
            tailscale,
            own: RwLock::default(),
            answers: tokio::sync::Mutex::default(),
        }
    }

    pub(crate) fn own(&self) -> Arc<Own> {
        Arc::clone(
            &self
                .own
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }

    /// Asks again who this PC is. Keeps what it knew when Tailscale cannot answer: a device is
    /// still only let in on an answer about it.
    pub(crate) async fn refresh(&self) -> (Arc<Own>, Vec<IpAddr>) {
        let status = match self.tailscale.status().await {
            Ok(json) => Own::parse(&json).map_err(io::Error::from),
            Err(error) => Err(error),
        };
        let (own, phones) = match status {
            Ok(status) => status,
            // Not installed is an ordinary state: the server is then for this PC only.
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                tracing::debug!("Tailscale is not installed or not for this build");
                return (self.own(), Vec::new());
            }
            Err(error) => {
                tracing::warn!(%error, "could not ask Tailscale for its status");
                return (self.own(), Vec::new());
            }
        };
        if own != *self.own() {
            // Held while both change, so that no answer about the old state is kept.
            let mut answers = self.answers.lock().await;
            answers.clear();
            *self
                .own
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Arc::new(own);
        }
        (self.own(), phones)
    }

    /// Whether the device at `address` belongs to this PC's user.
    pub(crate) async fn admit(&self, address: IpAddr) -> Result<(), Refusal> {
        let mut answers = self.answers.lock().await;
        if let Some((at, answer)) = answers.get(&address) {
            let good_for = match answer {
                Err(Refusal::Unknown) => UNANSWERED,
                _ => ANSWERED,
            };
            if at.elapsed() < good_for {
                return *answer;
            }
        }
        let answer = self.ask(address).await;
        if answers.len() >= REMEMBERED {
            answers.clear();
        }
        answers.insert(address, (Instant::now(), answer));
        answer
    }

    async fn ask(&self, address: IpAddr) -> Result<(), Refusal> {
        let json = self.tailscale.whois(address).await.map_err(|error| {
            tracing::warn!(%address, %error, "Tailscale did not say whose device connected");
            Refusal::Unknown
        })?;
        let device: WhoIs = serde_json::from_str(&json).map_err(|error| {
            tracing::warn!(%address, %error, "could not read Tailscale's answer");
            Refusal::Unknown
        })?;
        let own = self.own().user.ok_or(Refusal::NoOwner)?;
        if device.node.tags.is_some_and(|tags| !tags.is_empty()) {
            Err(Refusal::Tagged)
        } else if device.node.user == own {
            Ok(())
        } else {
            Err(Refusal::OtherUser)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where Tailscale is installed, too.
    #[cfg(debug_assertions)]
    #[tokio::test]
    async fn a_development_build_does_not_ask() {
        if std::env::var_os(vanish_tailnet::VARIABLE).is_some() {
            return;
        }
        let tailscale = Cli::new().unwrap();
        let error = tailscale.status().await.unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        assert_eq!(
            *Tailnet::new(std::sync::Arc::new(tailscale))
                .refresh()
                .await
                .0,
            Own::default()
        );
    }

    /// Read-only, against the installed Tailscale: `VANISH_TAILNET=1 cargo test -- --ignored installed`.
    #[tokio::test]
    #[ignore = "needs a running Tailscale"]
    async fn the_installed_tailscale_is_understood() {
        let tailnet = Tailnet::new(std::sync::Arc::new(Cli::new().unwrap()));
        let (own, _) = tailnet.refresh().await;
        assert!(!own.addresses.is_empty(), "Tailscale is not running");
        assert_eq!(tailnet.admit(own.addresses[0]).await, Ok(()));
        // An address of the tailnet's range that no device has.
        let nobody = "100.64.0.1".parse().unwrap();
        assert_eq!(tailnet.admit(nobody).await, Err(Refusal::Unknown));
    }
}
