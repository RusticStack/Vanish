//! Runs of the system's `ssh` program.

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::sync::OnceCell;
use tokio::time::Instant;

use crate::askpass::{self, Askpass, Broker, Secrets, Waited};
use crate::error::{SshError, classify};
use crate::process::{self, Guard, Tail};
use crate::target::SshTarget;
use crate::wsl;

/// How long each step may take.
#[derive(Debug, Clone, Copy)]
pub struct Timeouts {
    /// A short remote command.
    pub command: Duration,
    /// Until a tunnel is signed in; `ssh` may try several dead addresses first.
    pub connect: Duration,
    /// Installing or starting the server.
    pub launch: Duration,
    pub upload: Duration,
    /// Until the server answers through a new tunnel.
    pub ready: Duration,
    /// One request through a tunnel; several link round trips.
    pub probe: Duration,
    /// Until the person answers a password question.
    pub prompt: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Self {
            command: Duration::from_secs(60),
            connect: Duration::from_secs(90),
            launch: Duration::from_secs(200),
            upload: Duration::from_secs(900),
            ready: Duration::from_secs(20),
            probe: Duration::from_secs(5),
            prompt: Duration::from_secs(180),
        }
    }
}

#[derive(Debug, Clone)]
pub struct SshOptions {
    pub program: PathBuf,
    /// Instead of the user's config (`-F`).
    pub config_file: Option<PathBuf>,
    /// Without it a server that wants a password or passphrase fails.
    pub askpass: Option<Askpass>,
    pub timeouts: Timeouts,
    /// Only compact desktops may fetch a server missing from the package.
    pub deployment: Option<crate::Deployment>,
}

impl Default for SshOptions {
    fn default() -> Self {
        Self {
            program: PathBuf::from("ssh"),
            config_file: None,
            askpass: None,
            timeouts: Timeouts::default(),
            deployment: None,
        }
    }
}

/// What a command reads.
#[derive(Debug)]
pub(crate) enum Input {
    Text(String),
    File(PathBuf),
}

#[derive(Debug)]
pub(crate) struct Ssh {
    pub(crate) options: SshOptions,
    /// Whether the client is Microsoft's, which takes `SSH_ASKPASS` as a command line.
    win32: OnceCell<bool>,
}

/// An `ssh` command and whoever answers its questions.
pub(crate) struct Prepared {
    pub(crate) command: Command,
    pub(crate) broker: Option<Broker>,
}

impl Ssh {
    pub(crate) fn new(options: SshOptions) -> Self {
        Self {
            options,
            win32: OnceCell::new(),
        }
    }

    /// `ssh <options> -- <destination> <remote>`.
    pub(crate) async fn prepare(
        &self,
        target: &SshTarget,
        secrets: &Secrets,
        options: &[&str],
        remote: &[String],
    ) -> Result<Prepared, SshError> {
        if target.host().is_empty() {
            return Err(SshError::InvalidInput(
                "SSH target is missing its alias/hostname.".to_owned(),
            ));
        }
        if target.wsl {
            return Ok(Prepared {
                command: wsl::command(target, remote),
                broker: None,
            });
        }
        let mut command = Command::new(&self.options.program);
        if let Some(config) = &self.options.config_file {
            command.arg("-F").arg(config);
        }
        let batch = if self.options.askpass.is_some() {
            "BatchMode=no"
        } else {
            "BatchMode=yes"
        };
        // Vanish supplies its own command or forwards a port, so a host's `RemoteCommand` or
        // `RequestTTY` must not take over the session.
        for option in [
            batch,
            "ConnectTimeout=10",
            "RemoteCommand=none",
            "RequestTTY=no",
            // A lost connection must be noticed.
            "ServerAliveInterval=15",
            "ServerAliveCountMax=3",
        ] {
            command.args(["-o", option]);
        }
        if let Some(port) = target.port {
            command.args(["-p", &port.to_string()]);
        }
        command
            .args(options)
            .arg("--")
            .arg(target.destination())
            .args(remote);

        let broker = match &self.options.askpass {
            Some(askpass) => {
                let broker = Broker::new(
                    target,
                    askpass.prompts.clone(),
                    secrets.clone(),
                    self.options.timeouts.prompt,
                )
                .await?;
                command
                    .env("SSH_ASKPASS", self.askpass_value(askpass).await)
                    .env("SSH_ASKPASS_REQUIRE", "force")
                    .env(askpass::ENV, broker.channel()?);
                if cfg!(unix) && std::env::var_os("DISPLAY").is_none() {
                    command.env("DISPLAY", "vanish");
                }
                Some(broker)
            }
            None => {
                command
                    .env_remove("SSH_ASKPASS")
                    .env("SSH_ASKPASS_REQUIRE", "never");
                None
            }
        };
        process::prepare(&mut command);
        Ok(Prepared { command, broker })
    }

    async fn askpass_value(&self, askpass: &Askpass) -> OsString {
        let quoted = cfg!(windows)
            && *self
                .win32
                .get_or_init(|| async {
                    let mut command = Command::new(&self.options.program);
                    command.arg("-V").stdin(Stdio::null());
                    process::prepare(&mut command);
                    command.output().await.is_ok_and(|output| {
                        String::from_utf8_lossy(&output.stderr).contains("OpenSSH_for_Windows")
                    })
                })
                .await;
        if !quoted {
            return askpass.program.clone().into_os_string();
        }
        // Unquoted, it is split after a lower case ".exe" only.
        let mut value = OsString::from("\"");
        value.push(&askpass.program);
        value.push("\"");
        value
    }

    /// Runs a command to its end and returns what it printed.
    pub(crate) async fn run(
        &self,
        target: &SshTarget,
        secrets: &Secrets,
        options: &[&str],
        remote: &[String],
        input: Option<Input>,
        limit: Duration,
    ) -> Result<String, SshError> {
        let mut all = vec!["-T", "-o", "ClearAllForwardings=yes"];
        all.extend_from_slice(options);
        let Prepared {
            mut command,
            mut broker,
        } = self.prepare(target, secrets, &all, remote).await?;
        command.stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        });
        let file = match &input {
            Some(Input::File(path)) => {
                Some(tokio::fs::File::open(path).await.map_err(|error| {
                    SshError::local(&format!("Failed to read {}", path.display()), &error)
                })?)
            }
            _ => None,
        };
        let mut child =
            Guard::spawn(&mut command).map_err(|error| SshError::spawn(target, &error))?;
        let (stdin, stdout, stderr) = match child.child() {
            Some(child) => (child.stdin.take(), child.stdout.take(), child.stderr.take()),
            None => (None, None, None),
        };

        // A command that ends without reading all of its input breaks the pipe; its status says why.
        let write = async {
            let Some(mut pipe) = stdin else { return };
            match (input, file) {
                (Some(Input::Text(text)), _) => {
                    let _ = pipe.write_all(text.as_bytes()).await;
                }
                (_, Some(mut file)) => {
                    let _ = tokio::io::copy(&mut file, &mut pipe).await;
                }
                _ => {}
            }
            let _ = pipe.shutdown().await;
        };
        let mut out = Tail::default();
        let mut err = Tail::default();
        let finished = {
            let work = async {
                tokio::join!(write, drain(stdout, &mut out), drain(stderr, &mut err));
                child.wait().await
            };
            let waited = broker
                .as_ref()
                .map_or_else(Waited::default, |broker| broker.waited.clone());
            let refused = async {
                match broker.as_mut() {
                    Some(broker) => broker.serve().await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                biased;
                status = work => status.map_err(|error| SshError::local(&format!("Failed to run {}", target.program()), &error)),
                error = refused => Err(error),
                () = waited.deadline(Instant::now(), limit) => Err(SshError::TimedOut(format!(
                    "{} command timed out after {}ms.",
                    if target.wsl { "WSL" } else { "SSH" },
                    limit.as_millis()
                ))),
            }
        };
        match finished {
            Ok(Some(0)) => Ok(out.text()),
            Ok(code) => {
                let error = classify(target, code, &out.text(), &err.text());
                if matches!(error, SshError::AuthFailed(_)) {
                    secrets.clear();
                }
                Err(error)
            }
            Err(error) => {
                child.kill().await;
                Err(error)
            }
        }
    }

    /// What the config makes of `alias` (`ssh -G`); the alias itself when `ssh` cannot say.
    pub(crate) async fn resolve(&self, alias: &str) -> SshTarget {
        let alias = alias.trim().to_owned();
        let mut target = SshTarget {
            alias: alias.clone(),
            hostname: alias,
            username: None,
            port: None,
            wsl: false,
        };
        let printed = self
            .run(
                &target,
                &Secrets::default(),
                &["-G"],
                &[],
                None,
                self.options.timeouts.command,
            )
            .await;
        if let Ok(printed) = printed {
            apply_resolved(&mut target, &printed);
        }
        target
    }
}

pub(crate) fn apply_resolved(target: &mut SshTarget, printed: &str) {
    let value = |wanted: &str| {
        printed.lines().find_map(|line| {
            let (key, value) = line.trim().split_once(char::is_whitespace)?;
            (key == wanted).then(|| value.trim())
        })
    };
    if let Some(hostname) = value("hostname") {
        hostname.clone_into(&mut target.hostname);
    }
    target.username = value("user").map(str::to_owned);
    target.port = value("port").and_then(|port| port.parse().ok());
}

/// Reads a pipe to its end, keeping the last part.
pub(crate) async fn drain(pipe: Option<impl AsyncRead + Unpin>, into: &mut Tail) {
    let Some(mut pipe) = pipe else { return };
    // Both pipes are drained together. Inline arrays would enlarge every enclosing SSH future.
    let mut buffer = vec![0_u8; 4 * 1024];
    loop {
        match pipe.read(&mut buffer).await {
            Ok(0) | Err(_) => return,
            Ok(length) => into.push(&buffer[..length]),
        }
    }
}
