//! The forward from a local port to the server's port on the host, and reconnecting it.
//!
//! One `ssh` process carries it and nothing runs beside it: its exit is the signal. It holds a
//! session whose input is this process, so it also ends if the app dies. For a WSL distribution one
//! `wsl.exe` does the same, and the local port is ours, see `relay`.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::process::ChildStdin;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::askpass::{Secrets, Waited};
use crate::error::{SshError, classify};
use crate::process::{Guard, Tail};
use crate::relay::{self, READY_LINE};
use crate::remote::{self, Endpoint, Host, RemoteServer, ServerInstall};
use crate::ssh::{Prepared, Ssh, drain};
use crate::target::SshTarget;

/// Longest wait between attempts to reconnect.
const MAX_BACKOFF: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TunnelState {
    Connected(RemoteServer),
    /// The connection was lost; `error` is why it, or the last attempt, failed.
    Reconnecting {
        attempt: u32,
        error: SshError,
    },
    /// Trying again would not help. Connect again once the cause is dealt with.
    Failed(SshError),
    Closed,
}

#[derive(Debug)]
pub(crate) struct Link {
    pub(crate) ssh: Arc<Ssh>,
    pub(crate) install: Arc<ServerInstall>,
    pub(crate) target: SshTarget,
    pub(crate) secrets: Secrets,
}

impl Link {
    fn host(&self) -> Host<'_> {
        Host {
            ssh: &self.ssh,
            target: &self.target,
            secrets: &self.secrets,
        }
    }
}

/// One server in use. Clones share it; dropping the last one closes the tunnel.
#[derive(Debug, Clone)]
pub struct Connection {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    local_port: u16,
    state: watch::Receiver<TunnelState>,
    check: mpsc::Sender<bool>,
    cancel: CancellationToken,
    task: tokio::sync::Mutex<Option<JoinHandle<()>>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl Connection {
    /// The port on 127.0.0.1 that leads to the server. It stays the same across reconnects.
    #[must_use]
    pub fn local_port(&self) -> u16 {
        self.inner.local_port
    }

    #[must_use]
    pub fn http_base_url(&self) -> String {
        format!("http://127.0.0.1:{}/", self.inner.local_port)
    }

    #[must_use]
    pub fn ws_base_url(&self) -> String {
        format!("ws://127.0.0.1:{}/", self.inner.local_port)
    }

    #[must_use]
    pub fn state(&self) -> watch::Receiver<TunnelState> {
        self.inner.state.clone()
    }

    /// Call when the server cannot be reached: a dead forward is replaced, and a reconnect that
    /// is waiting tries now.
    pub fn check(&self) {
        // A full queue already holds a check.
        let _ = self.inner.check.try_send(false);
    }

    /// Call after the computer slept: `ssh` may hold a dead connection it has not noticed, so a
    /// forward that does not answer in time is replaced too.
    pub fn resumed(&self) {
        let _ = self.inner.check.try_send(true);
    }

    pub(crate) async fn close(&self) {
        self.inner.cancel.cancel();
        if let Some(task) = self.inner.task.lock().await.take() {
            // A task that panicked has already dropped its ssh process.
            let _ = task.await;
        }
    }

    /// Whether this connection can still be handed out.
    pub(crate) async fn usable(&self, probe_limit: Duration) -> bool {
        let connected = matches!(*self.inner.state.borrow(), TunnelState::Connected(_));
        connected && probe(self.inner.local_port, probe_limit).await != Answer::Closed
    }

    /// Installs or starts the server, then opens the tunnel.
    pub(crate) async fn open(link: Link, preferred: Option<u16>) -> Result<Self, SshError> {
        let server = link.host().ensure_server(&link.install).await?;
        let port = free_port(preferred).await?;
        let (tunnel, port) = match Tunnel::open(&link, port, &server.endpoint).await {
            // Something else took the port in the meantime.
            Err(SshError::Local(_)) => {
                let port = free_port(None).await?;
                (Tunnel::open(&link, port, &server.endpoint).await?, port)
            }
            opened => (opened?, port),
        };
        let (state_in, state) = watch::channel(TunnelState::Connected(server));
        let (check, checks) = mpsc::channel(1);
        let cancel = CancellationToken::new();
        let task = tokio::spawn(keep(link, port, tunnel, state_in, checks, cancel.clone()));
        Ok(Self {
            inner: Arc::new(Inner {
                local_port: port,
                state,
                check,
                cancel,
                task: tokio::sync::Mutex::new(Some(task)),
            }),
        })
    }
}

/// Watches the tunnel and reconnects it until closed.
async fn keep(
    link: Link,
    port: u16,
    mut tunnel: Tunnel,
    state: watch::Sender<TunnelState>,
    mut checks: mpsc::Receiver<bool>,
    cancel: CancellationToken,
) {
    loop {
        let mut error = loop {
            tokio::select! {
                () = cancel.cancelled() => {
                    tunnel.close().await;
                    state.send_replace(TunnelState::Closed);
                    return;
                }
                status = tunnel.child.wait() => break tunnel.exit_error(&link.target, status.ok().flatten()).await,
                Some(resumed) = checks.recv() => {
                    let dead = match probe(port, link.ssh.options.timeouts.probe).await {
                        Answer::Answered => false,
                        Answer::Closed => true,
                        // `ssh` closes the channel when nothing listens there, so silence
                        // is a live server that is only slow.
                        Answer::Silent => resumed,
                    };
                    if dead {
                        tunnel.close().await;
                        break SshError::Tunnel("The server did not answer through the tunnel.".to_owned());
                    }
                }
            }
        };
        tracing::info!(host = %link.target.destination(), %error, "SSH tunnel lost");

        let mut attempt = 0_u32;
        tunnel = loop {
            if error.is_permanent() {
                state.send_replace(TunnelState::Failed(error));
                return;
            }
            attempt = attempt.saturating_add(1);
            state.send_replace(TunnelState::Reconnecting {
                attempt,
                error: error.clone(),
            });
            // 1, 2, 4 ... seconds.
            let wait = Duration::from_secs(1 << attempt.min(7).saturating_sub(1)).min(MAX_BACKOFF);
            tokio::select! {
                () = cancel.cancelled() => {
                    state.send_replace(TunnelState::Closed);
                    return;
                }
                () = tokio::time::sleep(wait) => {}
                Some(_) = checks.recv() => {}
            }
            let again = async {
                let server = link.host().ensure_server(&link.install).await?;
                let tunnel = Tunnel::open(&link, port, &server.endpoint).await?;
                Ok::<_, SshError>((tunnel, server))
            };
            let opened = tokio::select! {
                () = cancel.cancelled() => {
                    state.send_replace(TunnelState::Closed);
                    return;
                }
                opened = again => opened,
            };
            match opened {
                Ok((tunnel, server)) => {
                    state.send_replace(TunnelState::Connected(server));
                    break tunnel;
                }
                Err(next) => error = next,
            }
        };
    }
}

struct Tunnel {
    child: Guard,
    /// Closing it ends the remote session, and with it `ssh`.
    input: Option<ChildStdin>,
    /// Holds the pipes of `wsl.exe` and the local port.
    carrying: Option<JoinHandle<()>>,
    errors: Arc<Mutex<Tail>>,
    reading: JoinHandle<()>,
}

impl Tunnel {
    /// Starts `ssh`, waits until it is signed in, then until the server answers through it.
    async fn open(link: &Link, local: u16, remote: &Endpoint) -> Result<Self, SshError> {
        let listener = if link.target.wsl {
            let listener = TcpListener::bind(("127.0.0.1", local)).await;
            Some(listener.map_err(|error| SshError::local("Failed to use a local port", &error))?)
        } else {
            None
        };
        let forward = forward(local, remote);
        let options = [
            "-T",
            "-o",
            "ExitOnForwardFailure=yes",
            // A refused forward is only told at this level.
            "-o",
            "LogLevel=INFO",
            // A shared master would outlive this process and keep the forward.
            "-o",
            "ControlMaster=no",
            "-o",
            "ControlPath=none",
            "-o",
            "ControlPersist=no",
            "-L",
            &forward,
        ];
        let command = if link.target.wsl {
            vec![remote::relay()]
        } else {
            vec![
                "sh".to_owned(),
                "-c".to_owned(),
                format!("'echo {READY_LINE}; exec cat >/dev/null'"),
            ]
        };
        let Prepared {
            command: mut ssh,
            mut broker,
        } = link
            .ssh
            .prepare(&link.target, &link.secrets, &options, &command)
            .await?;
        ssh.stdin(std::process::Stdio::piped());
        let mut child =
            Guard::spawn(&mut ssh).map_err(|error| SshError::spawn(&link.target, &error))?;
        let (input, output, stderr) = match child.child() {
            Some(child) => (child.stdin.take(), child.stdout.take(), child.stderr.take()),
            None => (None, None, None),
        };
        let errors = Arc::new(Mutex::new(Tail::default()));
        let reading = tokio::spawn(collect(stderr, Arc::clone(&errors)));
        let mut tunnel = Self {
            child,
            input,
            carrying: None,
            errors,
            reading,
        };

        let limit = link.ssh.options.timeouts.connect;
        let waited = broker
            .as_ref()
            .map_or_else(Waited::default, |broker| broker.waited.clone());
        let mut output = output.map(BufReader::new);
        let signed_in = async {
            let Some(output) = output.as_mut() else {
                return false;
            };
            let mut line = Vec::new();
            loop {
                line.clear();
                let read = (&mut *output).take(4096).read_until(b'\n', &mut line).await;
                match read {
                    Ok(0) | Err(_) => return false,
                    Ok(_) if line.trim_ascii() == READY_LINE.as_bytes() => return true,
                    Ok(_) => {}
                }
            }
        };
        let refused = async {
            match broker.as_mut() {
                Some(broker) => broker.serve().await,
                None => std::future::pending().await,
            }
        };
        let failure = tokio::select! {
            biased;
            ready = signed_in => (!ready).then_some(None),
            error = refused => Some(Some(error)),
            () = waited.deadline(Instant::now(), limit) => Some(Some(SshError::TimedOut(format!(
                "{} connection to {} did not come up within {}ms.",
                if link.target.wsl { "WSL" } else { "SSH" },
                link.target.host(),
                limit.as_millis()
            )))),
        };
        match failure {
            None => {}
            Some(Some(error)) => {
                tunnel.child.kill().await;
                return Err(error);
            }
            Some(None) => {
                // The output closed: `ssh` is ending and its status says why.
                let status =
                    tokio::time::timeout(Duration::from_secs(5), tunnel.child.wait()).await;
                let code = status.ok().and_then(Result::ok).flatten();
                let error = tunnel.exit_error(&link.target, code).await;
                if matches!(error, SshError::AuthFailed(_)) {
                    link.secrets.clear();
                }
                tunnel.child.kill().await;
                return Err(error);
            }
        }
        match (listener, output) {
            (Some(listener), Some(output)) => {
                let input = tunnel.input.take();
                tunnel.carrying =
                    input.map(|input| tokio::spawn(relay::forward(listener, output, input)));
            }
            // Nothing more is printed; keep the pipe open so a stray line cannot break it.
            (_, output) => {
                tokio::spawn(async move { drain(output, &mut Tail::default()).await });
            }
        }

        let timeouts = link.ssh.options.timeouts;
        let end = Instant::now() + timeouts.ready;
        let mut asked_whether_it_runs = false;
        loop {
            if probe(local, timeouts.probe).await == Answer::Answered {
                return Ok(tunnel);
            }
            // `ssh` could not open the channel. If the server is there, the SSH server refused it:
            // it says "connect failed" for a socket it may not forward to.
            if !asked_whether_it_runs && tunnel.stderr().contains("open failed") {
                asked_whether_it_runs = true;
                if link.host().runs(&link.install.binaries.version).await? {
                    let error = refused_forward(&link.target, remote, &tunnel.stderr());
                    tunnel.close().await;
                    return Err(error);
                }
            }
            if Instant::now() >= end {
                break;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        let mut message = "The server did not answer through the tunnel.".to_owned();
        for detail in [tunnel.stderr(), link.host().log_tail().await] {
            if !detail.trim().is_empty() {
                message.push_str("\n\n");
                message.push_str(&crate::error::tail(detail.trim()));
            }
        }
        tunnel.close().await;
        Err(SshError::Tunnel(message))
    }

    fn stderr(&self) -> String {
        self.errors
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .text()
    }

    async fn exit_error(&mut self, target: &SshTarget, code: Option<i32>) -> SshError {
        // Something `ssh` started can hold the pipe open; what was read is enough then.
        let _ = tokio::time::timeout(Duration::from_secs(1), &mut self.reading).await;
        let stderr = self.stderr();
        if stderr.contains("Could not request local forwarding") {
            return SshError::Local(stderr.trim().to_owned());
        }
        if stderr.trim().is_empty() && !target.wsl {
            return SshError::Connection(format!(
                "SSH tunnel exited unexpectedly for {} (exit {}).",
                target.host(),
                code.map_or_else(|| "unknown".to_owned(), |code| code.to_string())
            ));
        }
        classify(target, code, "", &stderr)
    }

    async fn close(&mut self) {
        if let Some(mut input) = self.input.take() {
            let _ = input.shutdown().await;
        }
        if let Some(carrying) = self.carrying.take() {
            carrying.abort();
            let _ = carrying.await;
        }
        if tokio::time::timeout(Duration::from_secs(2), self.child.wait())
            .await
            .is_err()
        {
            std::mem::replace(&mut self.child, Guard::none())
                .kill()
                .await;
        }
    }
}

/// What `-L` gets. In a socket path `ssh` reads `\` and `:` as its own, and expands `%` tokens.
fn forward(local: u16, remote: &Endpoint) -> String {
    match remote {
        Endpoint::Port(port) => format!("127.0.0.1:{local}:127.0.0.1:{port}"),
        Endpoint::Socket(path) => {
            let path = path
                .replace('\\', r"\\")
                .replace(':', r"\:")
                .replace('%', "%%");
            format!("127.0.0.1:{local}:{path}")
        }
    }
}

fn refused_forward(target: &SshTarget, remote: &Endpoint, stderr: &str) -> SshError {
    let (to, setting) = match remote {
        Endpoint::Socket(_) => ("a Unix socket", "AllowStreamLocalForwarding"),
        Endpoint::Port(_) => ("its port", "AllowTcpForwarding"),
    };
    SshError::ForwardingRefused(format!(
        "The SSH server on {} does not allow forwarding to {to}, which is how Vanish reaches its server there. In its sshd_config, {setting} must be yes or local and DisableForwarding must not be set, and your key must not be limited with restrict or no-port-forwarding.\n\n{}",
        target.host(),
        crate::error::tail(stderr.trim())
    ))
}

async fn collect(pipe: Option<tokio::process::ChildStderr>, into: Arc<Mutex<Tail>>) {
    let Some(mut pipe) = pipe else { return };
    let mut buffer = [0_u8; 1024];
    loop {
        match pipe.read(&mut buffer).await {
            Ok(0) | Err(_) => return,
            Ok(length) => into
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(&buffer[..length]),
        }
    }
}

async fn free_port(preferred: Option<u16>) -> Result<u16, SshError> {
    if let Some(port) = preferred
        && TcpListener::bind(("127.0.0.1", port)).await.is_ok()
    {
        return Ok(port);
    }
    let failed = |error| SshError::local("Failed to reserve a local port", &error);
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.map_err(failed)?;
    listener.local_addr().map(|a| a.port()).map_err(failed)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answer {
    Answered,
    /// Refused, or closed without a response.
    Closed,
    Silent,
}

/// Whether an HTTP server answers on the local end of a forward; any status will do.
async fn probe(port: u16, limit: Duration) -> Answer {
    let request = async {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).await?;
        let head = format!(
            "GET /.well-known/vanish/environment HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\
             x-vanish-app: ssh\r\nConnection: close\r\n\r\n"
        );
        stream.write_all(head.as_bytes()).await?;
        let mut start = [0_u8; 5];
        stream.read_exact(&mut start).await?;
        Ok::<_, std::io::Error>(&start == b"HTTP/")
    };
    match tokio::time::timeout(limit, request).await {
        Ok(Ok(true)) => Answer::Answered,
        Ok(_) => Answer::Closed,
        Err(_) => Answer::Silent,
    }
}
