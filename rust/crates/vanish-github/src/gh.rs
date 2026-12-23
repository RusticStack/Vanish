//! Runs the user's `gh`. Every GitHub request goes through it, so this crate never holds a token.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use tokio::sync::Semaphore;

use crate::error::{Error, Result};
use crate::process::{self, Failure, Output, Spec};

/// A burst of `gh` processes trips GitHub's secondary rate limit, and each holds tens of MB.
const CONCURRENCY: usize = 4;
const ACCOUNT_TTL: Duration = Duration::from_secs(5 * 60);
/// A missing login is asked about again sooner; a hung keyring must not stall every reader.
const MISSING_TTL: Duration = Duration::from_secs(10);

/// How to start `gh`.
#[derive(Debug, Clone)]
pub struct GhProgram {
    pub program: PathBuf,
    /// Added to every child's environment.
    pub env: Vec<(&'static str, String)>,
}

impl Default for GhProgram {
    fn default() -> Self {
        Self {
            program: "gh".into(),
            env: Vec::new(),
        }
    }
}

#[derive(Debug)]
struct Shared {
    program: GhProgram,
    permits: Semaphore,
    accounts: Mutex<HashMap<String, (Instant, Option<String>)>>,
}

#[derive(Debug, Clone)]
pub struct Gh {
    shared: Arc<Shared>,
}

/// One invocation.
pub(crate) struct Run {
    pub args: Vec<OsString>,
    pub cwd: Option<PathBuf>,
    pub stdin: Option<Vec<u8>>,
    pub timeout: Duration,
    pub max_output_bytes: usize,
}

impl Run {
    pub fn new<S: Into<OsString>>(args: impl IntoIterator<Item = S>) -> Self {
        Self {
            args: args.into_iter().map(Into::into).collect(),
            cwd: None,
            stdin: None,
            timeout: Duration::from_secs(30),
            max_output_bytes: 8 * 1024 * 1024,
        }
    }
}

pub(crate) enum RunError {
    Missing,
    Spawn(String),
    Timeout,
}

impl Gh {
    #[must_use]
    pub fn new(program: GhProgram) -> Self {
        Self {
            shared: Arc::new(Shared {
                program,
                permits: Semaphore::new(CONCURRENCY),
                accounts: Mutex::default(),
            }),
        }
    }

    /// The program as configured, for telling git to ask it for credentials.
    #[must_use]
    pub fn program(&self) -> String {
        self.shared.program.program.to_string_lossy().into_owned()
    }

    /// Runs `gh` to completion, whatever it exits with.
    pub(crate) async fn run(&self, run: Run) -> Result<Output, RunError> {
        let mut env: Vec<(&'static str, String)> = vec![
            // A debug log would hold the Authorization header.
            ("GH_DEBUG", String::new()),
            ("GH_PROMPT_DISABLED", "1".into()),
            ("GH_NO_UPDATE_NOTIFIER", "1".into()),
            ("GH_PAGER", String::new()),
            ("NO_COLOR", "1".into()),
        ];
        env.extend(disabled_session_bus().map(|value| ("DBUS_SESSION_BUS_ADDRESS", value)));
        env.extend(self.shared.program.env.iter().cloned());
        let spec = Spec {
            program: self.shared.program.program.clone().into_os_string(),
            args: run.args,
            cwd: run.cwd,
            env,
            stdin: run.stdin,
            timeout: run.timeout,
            max_output_bytes: run.max_output_bytes,
        };
        // The semaphore is never closed, so a failed acquire cannot happen.
        let _permit = self.shared.permits.acquire().await;
        process::run(spec).await.map_err(|failure| match failure {
            Failure::Spawn(error) if error.kind() == std::io::ErrorKind::NotFound => {
                RunError::Missing
            }
            Failure::Spawn(error) | Failure::Read(error) => RunError::Spawn(error.to_string()),
            Failure::Timeout => RunError::Timeout,
        })
    }

    /// The login `gh` uses for `host`, read from its configuration without a request.
    pub(crate) async fn account(&self, host: &str) -> Result<Option<String>> {
        {
            let accounts = self
                .shared
                .accounts
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if let Some((at, account)) = accounts.get(host) {
                let ttl = if account.is_some() {
                    ACCOUNT_TTL
                } else {
                    MISSING_TTL
                };
                if at.elapsed() < ttl {
                    return Ok(account.clone());
                }
            }
        }
        let mut run = Run::new(["config", "get", "user", "--host", host]);
        run.timeout = Duration::from_secs(10);
        let account = match self.run(run).await {
            Ok(output) if output.code == Some(0) => {
                Some(String::from_utf8_lossy(&output.stdout).trim().to_owned())
                    .filter(|login| is_login(login))
            }
            Ok(_) | Err(RunError::Timeout | RunError::Spawn(_)) => None,
            Err(RunError::Missing) => {
                return Err(Error::CliMissing {
                    host: host.to_owned(),
                });
            }
        };
        self.shared
            .accounts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(host.to_owned(), (Instant::now(), account.clone()));
        Ok(account)
    }

    /// Forgets the login of `host`: the user may have switched accounts.
    pub fn forget_account(&self, host: &str) {
        self.shared
            .accounts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(host);
    }
}

/// A GitHub login, with the underscore enterprise-managed ones carry.
fn is_login(text: &str) -> bool {
    (1..=39).contains(&text.len())
        && text.starts_with(|c: char| c.is_ascii_alphanumeric())
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// `gh` reads its keyring through godbus, which autolaunches a `dbus-launch` daemon that outlives
/// it when no session bus is configured or discoverable. Only then turn the bus off.
#[cfg(unix)]
fn disabled_session_bus() -> Option<String> {
    use std::os::unix::fs::MetadataExt;

    let address = std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap_or_default();
    if !address.is_empty() && address != "autolaunch:" {
        return None;
    }
    let uid = std::fs::metadata("/proc/self").ok()?.uid();
    let runtime = PathBuf::from(format!("/run/user/{uid}"));
    if runtime.join("bus").try_exists().unwrap_or(true) {
        return None;
    }
    let session = std::fs::read_to_string(runtime.join("dbus-session")).unwrap_or_default();
    let found = session
        .strip_prefix("DBUS_SESSION_BUS_ADDRESS=")
        .is_some_and(|rest| !rest.trim_end_matches(['\r', '\n']).is_empty());
    (!found).then(|| "disabled:".to_owned())
}

#[cfg(not(unix))]
fn disabled_session_bus() -> Option<String> {
    None
}
