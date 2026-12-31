//! Staying connected to one server.

use std::rc::Rc;
use std::time::{Duration, SystemTime};

use tokio::net::TcpStream;
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;
use vanish_contracts as contracts;
use vanish_contracts::{Rpc, methods};
use vanish_rpc::{
    Acks, CallError, Client, ClientOptions, ConnectError, Disconnect, Subscription, ws,
};

use crate::backoff;
use crate::config;
use crate::core::{Control, Core, Session};
use crate::mode::{Mode, Quiet};
use crate::reach::{self, Reach, Trouble};
use crate::{
    ConnectionStatus, Failure, FailureReason, Phase, ServerKey, ServerTarget, Stage, Wake, time,
};

const OPEN_TIMEOUT: Duration = Duration::from_secs(15);
const SETUP_TIMEOUT: Duration = Duration::from_secs(75);
const PING_INTERVAL: Duration = Duration::from_secs(10);
const PING_TIMEOUT: Duration = Duration::from_secs(15);
/// A session that lasted this long starts the retry ladder over.
const STABLE: Duration = Duration::from_secs(30);
const UNANSWERED: Duration = Duration::from_secs(1);

const HINT: &str = "It may be overloaded, asleep, or off the network.";
const PROTOCOL_VERSION: &str = "2";

/// The header the server demands of every client; a web page cannot send it.
pub(crate) const APP_HEADER: (&str, &str) = ("x-vanish-app", "vanish-client");

struct Live {
    session: Rc<Session>,
    /// The config stream; only the foreground follows it.
    config: Option<Subscription>,
    /// The timing this socket was opened with, if it is the quiet one.
    quiet: Option<Quiet>,
}

enum End {
    /// The session failed.
    Lost(Failure),
    /// It was given up on purpose; connect again at once.
    Replace,
    Removed,
}

struct Supervisor {
    core: Rc<Core>,
    key: ServerKey,
    target: Rc<ServerTarget>,
    control: mpsc::Receiver<Control>,
    mode: watch::Receiver<Mode>,
    offline: bool,
    attempt: u32,
    failures: u32,
    generation: u64,
    last_failure: Option<Failure>,
}

pub(crate) async fn supervise(
    core: Rc<Core>,
    key: ServerKey,
    target: Rc<ServerTarget>,
    control: mpsc::Receiver<Control>,
) {
    let mode = core.mode.subscribe();
    Supervisor {
        core,
        key,
        target,
        control,
        mode,
        offline: false,
        attempt: 0,
        failures: 0,
        generation: 0,
        last_failure: None,
    }
    .run()
    .await;
}

impl Supervisor {
    async fn run(mut self) {
        let mut woke_retry_used = false;
        loop {
            self.look_up_target();
            if *self.mode.borrow_and_update() == Mode::Parked {
                self.status(Phase::Offline, None, None);
                self.failures = 0;
                tokio::select! {
                    changed = self.mode.changed() => if changed.is_err() { return },
                    control = self.control.recv() => match control {
                        None => return,
                        Some(Control::Wake(Wake::Offline)) => self.offline = true,
                        Some(Control::Wake(Wake::Online | Wake::NetworkChanged)) => self.offline = false,
                        Some(_) => {}
                    }
                }
                continue;
            }
            if self.target.url.is_empty() {
                self.status(Phase::Available, None, None);
                match self.control.recv().await {
                    None => return,
                    Some(_) => continue,
                }
            }
            // The server on this computer needs no network.
            if self.offline && !self.target.this_machine {
                self.status(Phase::Offline, None, None);
                match self.control.recv().await {
                    None => return,
                    Some(Control::Wake(Wake::Online | Wake::NetworkChanged)) => {
                        self.offline = false;
                        self.failures = 0;
                    }
                    // An explicit retry ignores what the system says about the network.
                    Some(Control::Retry | Control::Moved) => self.failures = 0,
                    Some(_) => continue,
                }
                // This wait started offline. The phone may have parked before the network returned.
                if *self.mode.borrow() == Mode::Parked {
                    continue;
                }
            }
            self.attempt += 1;
            let generation = self.generation + 1;
            self.status(self.connecting(), Some(Stage::Opening), None);
            let mut woke = false;
            let quiet = self.mode.borrow_and_update().quiet().cloned();
            let outcome = {
                let establish = establish(
                    &self.core,
                    &self.key,
                    &self.target,
                    generation,
                    quiet.clone(),
                );
                tokio::pin!(establish);
                loop {
                    tokio::select! {
                        result = &mut establish => break Some(result),
                        changed = self.mode.changed() => {
                            if changed.is_err() {
                                return;
                            }
                            if !self.mode.borrow_and_update().accepts_socket(quiet.as_ref()) {
                                break None;
                            }
                        }
                        control = self.control.recv() => match control {
                            None => return,
                            Some(Control::Retry | Control::Moved) => break None,
                            Some(Control::Wake(Wake::Offline)) => {
                                self.offline = true;
                                if !self.target.this_machine {
                                    break None;
                                }
                            }
                            Some(Control::Wake(_)) => {
                                self.offline = false;
                                woke = true;
                            }
                        },
                    }
                }
            };
            let Some(outcome) = outcome else {
                continue;
            };
            match outcome {
                Ok(live) => {
                    self.generation = generation;
                    self.attempt = 0;
                    self.last_failure = None;
                    woke_retry_used = false;
                    let since = Instant::now();
                    let end = self.connected(live).await;
                    config::forget_pressure(&self.core, &self.key);
                    self.publish_session(None);
                    if since.elapsed() >= STABLE {
                        self.failures = 0;
                    }
                    match end {
                        End::Removed => return,
                        End::Replace => self.failures = 0,
                        End::Lost(failure) => {
                            self.failures += 1;
                            let delay = match &quiet {
                                Some(quiet) => quiet.retry_after(self.failures),
                                None if self.failures == 1 => {
                                    Some(backoff::first_loss_delay(backoff::jitter()))
                                }
                                None => {
                                    Some(backoff::retry_delay(self.failures - 1, backoff::jitter()))
                                }
                            };
                            self.last_failure = Some(failure);
                            if !self.wait(delay).await {
                                return;
                            }
                        }
                    }
                }
                Err(failure) if failure.reason.is_blocking() => {
                    let phase = if failure.reason == FailureReason::Unsupported {
                        Phase::Unsupported
                    } else {
                        Phase::Error
                    };
                    self.last_failure = Some(failure);
                    self.status(phase, None, None);
                    if !self.wait(None).await {
                        return;
                    }
                }
                Err(failure) => {
                    self.failures += 1;
                    // The app woke while this attempt ran: it may have failed only for that.
                    let early = woke && self.failures > 1 && !woke_retry_used;
                    woke_retry_used |= early;
                    let step = if early { 0 } else { self.failures - 1 };
                    let delay = match &quiet {
                        Some(quiet) => quiet.retry_after(self.failures),
                        None => Some(backoff::retry_delay(step, backoff::jitter())),
                    };
                    self.last_failure = Some(failure);
                    if !self.wait(delay).await {
                        return;
                    }
                }
            }
        }
    }

    fn look_up_target(&mut self) {
        let target = self
            .core
            .with(|state| Some(state.servers.get(&self.key)?.target.clone()));
        if let Some(target) = target {
            self.target = target;
        }
    }

    fn connecting(&self) -> Phase {
        if self.attempt <= 1 && self.last_failure.is_none() {
            Phase::Connecting
        } else {
            Phase::Reconnecting
        }
    }

    fn status(&self, phase: Phase, stage: Option<Stage>, retry_at: Option<SystemTime>) {
        let status = ConnectionStatus {
            phase,
            stage,
            attempt: self.attempt,
            generation: self.generation,
            failure: (phase != Phase::Connected && phase != Phase::Offline)
                .then(|| self.last_failure.clone())
                .flatten(),
            retry_at,
        };
        self.core.with(|state| {
            if let Some((server, changes)) = state.server(&self.key) {
                if server.connection != status {
                    server.connection = status;
                    changes.connection = true;
                }
                server.unsynced(self.mode.borrow().lists_live());
            }
        });
    }

    fn publish_session(&self, session: Option<Rc<Session>>) {
        self.core.with(|state| {
            if let Some(server) = state.servers.get(&self.key) {
                if session.is_none() {
                    server.unsynced(self.mode.borrow().lists_live());
                }
                server.session.send_replace(session);
            }
        });
    }

    /// Waits out a backoff, or for something that makes a new attempt worthwhile.
    async fn wait(&mut self, delay: Option<Duration>) -> bool {
        if let Some(delay) = delay {
            let retry_at = SystemTime::now().checked_add(delay);
            self.status(Phase::Reconnecting, None, retry_at);
        } else if self
            .last_failure
            .as_ref()
            .is_some_and(|f| !f.reason.is_blocking())
        {
            self.status(Phase::Reconnecting, None, None);
        }
        let sleep = async {
            match delay {
                Some(delay) => tokio::time::sleep(delay).await,
                None => std::future::pending().await,
            }
        };
        tokio::pin!(sleep);
        loop {
            tokio::select! {
                () = &mut sleep => return true,
                changed = self.mode.changed() => {
                    self.failures = 0;
                    return changed.is_ok();
                }
                control = self.control.recv() => match control {
                    None => return false,
                    Some(Control::Wake(Wake::Offline)) => {
                        self.offline = true;
                        if !self.target.this_machine {
                            return true;
                        }
                    }
                    Some(Control::Retry | Control::Moved | Control::Wake(_)) => {
                        self.offline = false;
                        self.failures = 0;
                        return true;
                    }
                },
            }
        }
    }

    /// Runs one session until it ends.
    async fn connected(&mut self, live: Live) -> End {
        let Live {
            session,
            mut config,
            quiet,
        } = live;
        // The mode may have changed while the socket was being set up.
        if !self.mode.borrow().accepts_socket(quiet.as_ref()) {
            session.client.close();
            return End::Replace;
        }
        if !self.mode.borrow().is_foreground() {
            config = None;
            config::forget_pressure(&self.core, &self.key);
        }
        self.publish_session(Some(session.clone()));
        self.status(Phase::Connected, None, None);
        let closed = session.client.closed();
        tokio::pin!(closed);
        let mut awaiting = session.client.awaiting_reply();
        let mut unanswered: Option<(Instant, u64)> = None;
        let local = self.target.this_machine || is_loopback(&self.target.url);
        let network_probe = Duration::from_secs(if local { 3 } else { 15 });
        loop {
            let silence = async {
                match unanswered {
                    Some((since, _)) => tokio::time::sleep_until(since + UNANSWERED).await,
                    None => std::future::pending().await,
                }
            };
            let events = async {
                match &mut config {
                    Some(config) => config.next_chunk().await,
                    None => std::future::pending().await,
                }
            };
            let probe = tokio::select! {
                reason = &mut closed => return End::Lost(self.disconnected(&reason)),
                changed = self.mode.changed() => {
                    if changed.is_err() {
                        return End::Removed;
                    }
                    let mode = self.mode.borrow_and_update().clone();
                    if !mode.accepts_socket(quiet.as_ref()) {
                        session.client.close();
                        return End::Replace;
                    }
                    if !mode.is_foreground() {
                        config = None;
                        config::forget_pressure(&self.core, &self.key);
                    } else if config.is_none() {
                        match subscribe_config(&session.client, &self.target.label).await {
                            Ok(subscription) => config = Some(subscription),
                            Err(failure) => return End::Lost(failure),
                        }
                    }
                    None
                }
                chunk = events => match chunk {
                    Some(Ok(events)) => {
                        match config::apply(&self.core, &self.key, &self.target.label, &events) {
                            Ok(()) => None,
                            Err(failure) => return End::Lost(failure),
                        }
                    }
                    Some(Err(CallError::Disconnected(reason))) => {
                        return End::Lost(self.disconnected(&reason));
                    }
                    Some(Err(error)) => {
                        return End::Lost(rpc_failure(&self.target.label, &error));
                    }
                    None => return End::Lost(Failure::new(
                        FailureReason::RemoteUnavailable,
                        format!("{} config subscription ended.", self.target.label),
                    )),
                },
                control = self.control.recv() => match control {
                    None => return End::Removed,
                    Some(Control::Retry) => Some((Duration::from_secs(3), 1)),
                    Some(Control::Moved) => {
                        session.client.close();
                        return End::Replace;
                    }
                    Some(Control::Wake(Wake::Offline)) => {
                        self.offline = true;
                        // In the background nothing is worth a probe: wait for the network.
                        if quiet.is_some() && !self.target.this_machine {
                            session.client.close();
                            return End::Replace;
                        }
                        Some((Duration::from_secs(3), 1))
                    }
                    Some(Control::Wake(Wake::Online | Wake::NetworkChanged)) => {
                        self.offline = false;
                        Some((network_probe, 1))
                    }
                    Some(Control::Wake(Wake::Foreground)) => {
                        self.resubscribe();
                        Some((Duration::from_secs(15), 2))
                    }
                    Some(Control::Wake(Wake::Resumed)) => {
                        self.resubscribe();
                        Some((Duration::from_millis(1_500), 1))
                    }
                },
                changed = awaiting.changed() => {
                    let waiting = changed.is_ok() && *awaiting.borrow_and_update();
                    unanswered = waiting
                        .then(|| (Instant::now(), session.client.inbound_messages()));
                    None
                }
                () = silence => {
                    // A request is out and nothing at all has arrived since.
                    let silent = unanswered
                        .take()
                        .is_some_and(|(_, seen)| seen == session.client.inbound_messages());
                    silent.then_some((Duration::from_secs(15), 1))
                }
            };
            if let Some((timeout, tries)) = probe
                && !answers(&session.client, timeout, tries).await
            {
                self.failures = 0;
                if timeout >= Duration::from_secs(3) {
                    self.last_failure = Some(Failure::new(
                        FailureReason::Timeout,
                        format!(
                            "{} did not respond to a connection health check.",
                            self.target.label
                        ),
                    ));
                }
                session.client.close();
                return End::Replace;
            }
        }
    }

    fn resubscribe(&self) {
        self.core.with(|state| {
            if let Some(server) = state.servers.get(&self.key) {
                server.resubscribe.notify_waiters();
            }
        });
    }

    fn disconnected(&self, reason: &Disconnect) -> Failure {
        let label = &self.target.label;
        let message = match reason {
            Disconnect::PingTimeout => format!(
                "{label} stopped responding for {}s. {HINT}",
                PING_TIMEOUT.as_secs()
            ),
            _ => format!("{label} disconnected."),
        };
        Failure::new(FailureReason::Transport, message)
    }
}

pub(crate) fn is_loopback(url: &str) -> bool {
    crate::http::authority(url).is_some_and(|authority| {
        authority.starts_with("127.")
            || authority.starts_with("[::1]")
            || authority.starts_with("localhost")
    })
}

async fn answers(client: &Client, timeout: Duration, tries: u32) -> bool {
    for _ in 0..tries {
        let probe = client.call(methods::ServerProbe::METHOD.name(), &contracts::Empty {});
        match tokio::time::timeout(timeout, probe).await {
            // Any answer, even a refusal, proves the socket carries frames.
            Ok(Ok(_) | Err(CallError::Failed(_) | CallError::Defect(_))) => return true,
            Ok(Err(_)) => return false,
            Err(_) => {}
        }
    }
    false
}

/// The heartbeat to ask of the server on the quiet connection, in seconds. Twice the client's
/// keep-alive never fires while the client pings, yet lets the server notice a phone that is
/// gone; past the server's limit of 30 minutes it would fire, so none is asked for.
fn server_heartbeat(keep_alive: Duration) -> u64 {
    let seconds = keep_alive.as_secs().max(1).saturating_mul(2);
    if seconds <= 30 * 60 { seconds } else { 0 }
}

fn socket_url(target: &ServerTarget, quiet: Option<&Quiet>) -> Option<String> {
    let authority = crate::http::authority(&target.url)?;
    let mut url = format!("ws://{authority}/ws?orchestrationProtocol={PROTOCOL_VERSION}");
    if let Some(quiet) = quiet {
        url.push_str(&format!(
            "&heartbeatSeconds={}",
            server_heartbeat(quiet.keep_alive)
        ));
    }
    Some(url)
}

fn timed_out(label: &str) -> Failure {
    Failure::new(
        FailureReason::Timeout,
        format!("{label} did not respond during connection setup."),
    )
}

async fn open(url: &str, reach: Reach) -> std::io::Result<TcpStream> {
    let authority = crate::http::authority(url).unwrap_or_default();
    let stream = reach::connect(authority, reach).await?;
    stream.set_nodelay(true)?;
    Ok(stream)
}

fn no_way(target: &ServerTarget, error: std::io::Error) -> Failure {
    if target.reach == Reach::Anywhere {
        return connect_failure(&target.label, &error.into());
    }
    let trouble = reach::trouble(&error);
    let reason = match trouble {
        // Asking again cannot help: only another address can.
        Trouble::NotTailnet => FailureReason::Configuration,
        _ => FailureReason::Network,
    };
    Failure::new(reason, trouble.to_string())
}

fn connect_failure(label: &str, error: &ConnectError) -> Failure {
    let no_socket = format!("{label} could not establish a WebSocket connection.");
    match error {
        ConnectError::Url(_) => Failure::new(FailureReason::Configuration, no_socket),
        ConnectError::Timeout => timed_out(label),
        ConnectError::Handshake(ws::HandshakeError::Refused { status }) => match status {
            401 => Failure::new(FailureReason::Authentication, no_socket),
            403 => Failure::new(
                FailureReason::Permission,
                format!(
                    "{label} does not let this device in. Both must belong to the same \
                     Tailscale user."
                ),
            ),
            // The server's answer to a protocol it does not speak.
            426 => Failure::new(
                FailureReason::Unsupported,
                format!(
                    "This client is not supported by this server. Update your app or use a \
                     compatible release to connect to {label}."
                ),
            ),
            _ => Failure::new(FailureReason::RemoteUnavailable, no_socket),
        },
        ConnectError::Handshake(_) => Failure::new(FailureReason::Network, no_socket),
    }
}

fn rpc_failure(label: &str, error: &CallError) -> Failure {
    match error {
        CallError::Protocol(_) | CallError::Encode(_) => Failure::new(
            FailureReason::Transport,
            format!("{label} connection failed unexpectedly."),
        ),
        CallError::Disconnected(Disconnect::PingTimeout) => Failure::new(
            FailureReason::Transport,
            format!(
                "{label} stopped responding for {}s. {HINT}",
                PING_TIMEOUT.as_secs()
            ),
        ),
        CallError::Disconnected(_) => {
            Failure::new(FailureReason::Transport, format!("{label} disconnected."))
        }
        CallError::Failed(_) | CallError::Defect(_) => {
            let message = crate::errors::refusal::<methods::SubscribeServerConfig>(error)
                .map_or_else(
                    || format!("{label} connection failed unexpectedly."),
                    |refusal| refusal.message,
                );
            Failure::new(FailureReason::RemoteUnavailable, message)
        }
    }
}

/// Opens a socket and reads the server's config, which makes the session usable.
async fn establish(
    core: &Rc<Core>,
    key: &ServerKey,
    target: &ServerTarget,
    generation: u64,
    quiet: Option<Quiet>,
) -> Result<Live, Failure> {
    let label = &target.label;
    let url = socket_url(target, quiet.as_ref()).ok_or_else(|| {
        Failure::new(
            FailureReason::Configuration,
            format!("{label} could not establish a WebSocket connection."),
        )
    })?;
    let headers = vec![(APP_HEADER.0.to_owned(), APP_HEADER.1.to_owned())];
    let stream = tokio::time::timeout(OPEN_TIMEOUT, open(&url, target.reach))
        .await
        .map_err(|_| timed_out(label))?
        .map_err(|error| no_way(target, error))?;
    let client = Client::connect_over(
        stream,
        &url,
        ClientOptions {
            headers,
            open_timeout: OPEN_TIMEOUT,
            ping_interval: quiet.as_ref().map_or(PING_INTERVAL, |q| q.keep_alive),
            ping_timeout: quiet
                .as_ref()
                .map_or(PING_TIMEOUT, |q| q.keep_alive + PING_TIMEOUT),
            ping_group: quiet.as_ref().map(|_| core.pings.clone()),
            ..ClientOptions::default()
        },
    )
    .await
    .map_err(|error| connect_failure(label, &error))?;
    // On the quiet socket verify the same peer that will receive the notification cursor.
    // Older servers omit the id from the probe. Read just their first config below.
    if quiet.is_some()
        && let Some(id) = tokio::time::timeout(SETUP_TIMEOUT, probe_identity(&client, label))
            .await
            .map_err(|_| timed_out(label))??
    {
        config::confirm(core, key, target, &id).await?;
        return Ok(Live {
            session: Rc::new(Session { client, generation }),
            config: None,
            quiet,
        });
    }
    core.with(|state| {
        if let Some((server, changes)) = state.server(key) {
            server.connection.stage = Some(Stage::Synchronizing);
            changes.connection = true;
        }
    });
    let asked = time::now();
    let first = async {
        let mut config = subscribe_config(&client, label).await?;
        match config.next_chunk().await {
            Some(Ok(events)) => Ok((config, events)),
            Some(Err(error)) => Err(rpc_failure(label, &error)),
            None => Err(Failure::new(
                FailureReason::RemoteUnavailable,
                format!("{label} config subscription ended."),
            )),
        }
    };
    let (config, events) = tokio::time::timeout(SETUP_TIMEOUT, first)
        .await
        .map_err(|_| timed_out(label))??;
    let environment = config::first(core, key, target, asked, &events).await?;
    if let Some(window) = environment.capabilities.ws_ack_window {
        client.set_ack_window(u32::try_from(window).unwrap_or(1));
    }
    Ok(Live {
        session: Rc::new(Session { client, generation }),
        config: quiet.is_none().then_some(config),
        quiet,
    })
}

async fn probe_identity(
    client: &Client,
    label: &str,
) -> Result<Option<contracts::EnvironmentId>, Failure> {
    let answer = match client
        .call(methods::ServerProbe::METHOD.name(), &contracts::Empty {})
        .await
    {
        Ok(answer) => answer,
        Err(error) if crate::attention::unknown_method(&error) => return Ok(None),
        Err(error) => return Err(rpc_failure(label, &error)),
    };
    let probe =
        contracts::json::from_str::<contracts::ServerProbeOutput>(answer.get()).map_err(|_| {
            Failure::new(
                FailureReason::Unsupported,
                format!("{label} sent an unreadable server identity."),
            )
        })?;
    Ok(probe.environment_id)
}

async fn subscribe_config(client: &Client, label: &str) -> Result<Subscription, Failure> {
    client
        .subscribe(
            methods::SubscribeServerConfig::METHOD.name(),
            &config::subscription_input(),
            Acks::Batched,
        )
        .await
        .map_err(|error| rpc_failure(label, &error))
}
