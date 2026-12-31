//! The state on the thread, and what each command does to it.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::sync::{Notify, mpsc, oneshot};
use tokio::task::{AbortHandle, spawn_blocking, spawn_local};
use vanish_ssh::{
    Askpass, ClaudeFiles, Connection, DiscoveredHost, HostSource, PasswordPrompt, Platform,
    ServerInstall, SshError, SshServers, SshTarget, TunnelState,
};
use vanish_tailnet::computers::{self as tailnet, Peer, Tailnet};

use crate::diagnosis::diagnose;
use crate::environment::{self, Environment, PORT};
use crate::saved::{self, Kind, LOCAL, Saved, SavedMachine};
use crate::{
    Found, Latest, Machine, MachineError, MachineKind, Options, Prompt, Snapshot, TailscalePhase,
    Way,
};

#[cfg(test)]
mod tests;
mod updates;
mod worker;

use worker::Worker;

pub(crate) type Job = Box<dyn FnOnce(Rc<Hub>) + Send>;

/// Longest pause between attempts at a server that does not answer.
const MAX_PAUSE: Duration = Duration::from_secs(60);
/// How long closing the tunnels may hold up the end of the app.
const CLOSING: Duration = Duration::from_secs(1);

/// The way to one SSH server.
struct Link {
    task: AbortHandle,
    generation: u64,
    retry: Arc<Notify>,
    way: Way,
    connection: Option<Connection>,
    managed: bool,
    version: Option<String>,
    claude: Worker,
}

impl Drop for Link {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct Seen {
    id: String,
    peer: Peer,
    /// None while it is off or did not answer as Vanish.
    environment: Option<Environment>,
}

struct Distribution {
    id: String,
    name: String,
}

struct Asked {
    prompt: Prompt,
    answer: oneshot::Sender<Option<String>>,
}

struct State {
    saved: Saved,
    /// The list could not be read: nothing may overwrite it.
    error: Option<String>,
    links: HashMap<String, Link>,
    opened: u64,
    updates: updates::Updates,
    tailnet: Option<Tailnet>,
    seen: Vec<Seen>,
    /// The WSL distributions of this computer.
    distributions: Vec<Distribution>,
    prompts: Vec<Asked>,
    asked: u64,
    probing: Option<AbortHandle>,
}

pub(crate) struct Hub {
    state: RefCell<State>,
    latest: Latest,
    on_change: Box<dyn Fn() + Send + Sync>,
    ssh: SshServers,
    file: PathBuf,
    writer: Arc<tokio::sync::Mutex<()>>,
    port_waiting: Cell<bool>,
    home: Option<PathBuf>,
    tailscale: Option<PathBuf>,
    wsl: bool,
    app_version: String,
}

fn now() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| {
        u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
    })
}

fn publish(latest: &Latest, on_change: &dyn Fn(), next: Snapshot) {
    {
        let mut held = latest.lock().unwrap_or_else(PoisonError::into_inner);
        if **held == next {
            return;
        }
        *held = Arc::new(next);
    }
    on_change();
}

impl Hub {
    pub fn new(
        options: Options,
        latest: Latest,
        prompts: mpsc::Sender<PasswordPrompt>,
    ) -> Option<Self> {
        let (saved, error) = match saved::read(&options.file) {
            Ok(saved) => (saved, None),
            Err(error) => (Saved::default(), Some(error)),
        };
        let app_version = options.binaries.version.clone();
        let mut ssh = options.ssh;
        ssh.askpass = options.askpass.map(|program| Askpass { program, prompts });
        let ssh = match SshServers::new(
            ssh,
            ServerInstall {
                binaries: options.binaries,
                launcher_id: Some(saved.launcher_id.clone()),
            },
        ) {
            Ok(ssh) => ssh,
            Err(error) => {
                publish(
                    &latest,
                    &options.on_change,
                    Snapshot {
                        error: Some(error.to_string()),
                        ..Snapshot::default()
                    },
                );
                return None;
            }
        };
        let hub = Self {
            state: RefCell::new(State {
                saved,
                error,
                links: HashMap::new(),
                opened: 0,
                updates: updates::Updates::default(),
                tailnet: None,
                seen: Vec::new(),
                distributions: Vec::new(),
                prompts: Vec::new(),
                asked: 0,
                probing: None,
            }),
            latest,
            on_change: options.on_change,
            ssh,
            file: options.file,
            writer: Arc::default(),
            port_waiting: Cell::new(false),
            home: options.home,
            tailscale: options.tailscale,
            wsl: options.wsl,
            app_version,
        };
        publish(&hub.latest, &hub.on_change, hub.snapshot());
        Some(hub)
    }

    fn with<R>(&self, change: impl FnOnce(&mut State) -> R) -> R {
        let result = change(&mut self.state.borrow_mut());
        publish(&self.latest, &self.on_change, self.snapshot());
        result
    }

    fn snapshot(&self) -> Snapshot {
        let state = self.state.borrow();
        let mut machines: Vec<Machine> = state
            .saved
            .machines
            .iter()
            .map(|saved| self.row(&state, saved))
            .collect();
        // Those that nobody switched on yet: of this computer, then what Tailscale knows.
        machines.extend(
            state
                .distributions
                .iter()
                .filter(|row| !is_saved(&state.saved, &row.name))
                .map(|row| self.row(&state, &untouched_distribution(row))),
        );
        machines.extend(
            state
                .seen
                .iter()
                .filter(|seen| saved_peer(&state.saved, &seen.peer.name).is_none())
                .map(|seen| {
                    let mut machine = SavedMachine::new(seen.id.clone(), kind_of(&seen.peer));
                    machine.enabled = false;
                    self.row(&state, &machine)
                }),
        );
        Snapshot {
            machines,
            tailscale: state.tailnet.as_ref().map(|tailnet| match tailnet {
                Tailnet::Missing => (TailscalePhase::Missing, None),
                Tailnet::Off => (TailscalePhase::Off, None),
                Tailnet::On { name, .. } => (TailscalePhase::On, Some(name.clone())),
            }),
            load_balancing: state.saved.load_balancing,
            prompts: state
                .prompts
                .iter()
                .map(|asked| asked.prompt.clone())
                .collect(),
            error: state.error.clone(),
        }
    }

    fn row(&self, state: &State, saved: &SavedMachine) -> Machine {
        let named = |own: &str| {
            if saved.label.is_empty() {
                own.to_owned()
            } else {
                saved.label.clone()
            }
        };
        let row = Machine {
            id: saved.id.clone(),
            environment_id: saved.environment_id.clone(),
            kind: MachineKind::Local,
            label: named("This computer"),
            address: String::new(),
            enabled: saved.enabled,
            pinned: saved.pinned,
            weight: saved.weight,
            way: if saved.enabled { Way::Open } else { Way::Off },
            url: None,
            link_generation: 0,
            version: Some(self.app_version.clone()),
            managed: false,
            sending_claude: false,
            retry_claude: false,
            has_vanish: Some(true),
        };
        match &saved.kind {
            Kind::Local => row,
            Kind::Tailscale { name, address, .. } => {
                let seen = state.seen.iter().find(|seen| seen.peer.name == *name);
                let address = seen.map_or(address, |seen| &seen.peer.address);
                let environment = seen.and_then(|seen| seen.environment.as_ref());
                let short = name.split('.').next().unwrap_or(name);
                let away = seen.is_some_and(|seen| !seen.peer.online);
                Machine {
                    kind: MachineKind::Tailscale,
                    label: named(environment.map_or(short, |environment| &environment.label)),
                    address: short.to_owned(),
                    way: match (away, saved.enabled) {
                        (true, _) => Way::Offline,
                        (false, true) => Way::Open,
                        (false, false) => Way::Off,
                    },
                    // The client keeps trying an address, also of a computer that is away.
                    url: saved.enabled.then(|| ws_url(address)),
                    version: environment.and_then(|environment| environment.server_version.clone()),
                    has_vanish: seen.map(|_| environment.is_some()),
                    ..row
                }
            }
            Kind::Ssh { .. } | Kind::Wsl { .. } => {
                let link = state.links.get(&saved.id);
                let (kind, name, address) = match &saved.kind {
                    Kind::Ssh { target, .. } => {
                        (MachineKind::Ssh, &target.alias, target.to_string())
                    }
                    Kind::Wsl { distribution, .. } => {
                        (MachineKind::Wsl, distribution, distribution.clone())
                    }
                    _ => return row,
                };
                Machine {
                    kind,
                    label: named(name),
                    address,
                    way: link.map_or(Way::Off, |link| link.way.clone()),
                    url: link
                        .filter(|link| link.way == Way::Open)
                        .and_then(|link| link.connection.as_ref())
                        .map(Connection::ws_base_url),
                    link_generation: link.map_or(0, |link| link.generation),
                    version: link.and_then(|link| link.version.clone()),
                    managed: link.is_some_and(|link| link.managed),
                    sending_claude: link.is_some_and(|link| link.claude.sending()),
                    retry_claude: link
                        .is_some_and(|link| link.way == Way::Open && link.claude.failed()),
                    has_vanish: None,
                    ..row
                }
            }
        }
    }

    fn find(&self, id: &str) -> Result<SavedMachine, MachineError> {
        let state = self.state.borrow();
        if let Some(saved) = state.saved.machines.iter().find(|machine| machine.id == id) {
            return Ok(saved.clone());
        }
        if let Some(row) = state.distributions.iter().find(|row| row.id == id) {
            return Ok(untouched_distribution(row));
        }
        let seen = state.seen.iter().find(|seen| seen.id == id);
        let seen = seen.ok_or(MachineError::Gone)?;
        let mut machine = SavedMachine::new(id.to_owned(), kind_of(&seen.peer));
        machine.environment_id = seen
            .environment
            .as_ref()
            .and_then(|env| env.environment_id.clone());
        machine.enabled = false;
        Ok(machine)
    }

    fn target(&self, id: &str) -> Result<SshTarget, MachineError> {
        let (target, _) = self.find(id)?.kind.target().ok_or(MachineError::NotSsh)?;
        Ok(target)
    }

    async fn save(&self) -> Result<(), MachineError> {
        self.write(false).await
    }

    async fn write(&self, port_only: bool) -> Result<(), MachineError> {
        // Select the latest list only when its writer is free. Even a cancelled waiter
        // cannot let a second write pass a rename still running on a worker.
        let guard = self.writer.clone().lock_owned().await;
        if !self.port_waiting.replace(false) && port_only {
            return Ok(());
        }
        let saved = {
            let state = self.state.borrow();
            if let Some(error) = &state.error {
                return Err(MachineError::Read(error.clone()));
            }
            state.saved.clone()
        };
        let file = self.file.clone();
        spawn_blocking(move || {
            let _guard = guard;
            saved::write(&file, &saved)
        })
        .await
        .map_err(|error| MachineError::Save(std::io::Error::other(error)))?
        .map_err(MachineError::Save)
    }

    fn link(&self, id: &str, change: impl FnOnce(&mut Link)) {
        self.with(|state| state.links.get_mut(id).map(change));
    }

    pub fn cancel_probe(&self) {
        if let Some(probing) = self.state.borrow_mut().probing.take() {
            probing.abort();
        }
    }

    pub fn retry(&self, id: &str) -> Result<(), MachineError> {
        let state = self.state.borrow();
        if let Some(link) = state.links.get(id) {
            link.retry.notify_one();
            if let Some(connection) = &link.connection {
                connection.check();
            }
        }
        Ok(())
    }

    pub fn check(&self, id: &str) {
        let state = self.state.borrow();
        if let Some(connection) = state
            .links
            .get(id)
            .and_then(|link| link.connection.as_ref())
        {
            connection.check();
        }
    }

    pub fn resumed(&self) {
        for link in self.state.borrow().links.values() {
            link.retry.notify_one();
            if let Some(connection) = &link.connection {
                connection.resumed();
            }
        }
    }

    pub fn answer(&self, id: u64, text: Option<String>) {
        let asked = self.with(|state| {
            let index = state
                .prompts
                .iter()
                .position(|asked| asked.prompt.id == id)?;
            Some(state.prompts.remove(index))
        });
        if let Some(asked) = asked {
            // Fails when `ssh` gave up in the meantime.
            let _ = asked.answer.send(text);
        }
    }
}

fn ws_url(address: &str) -> String {
    if address.contains(':') {
        format!("ws://[{address}]:{PORT}")
    } else {
        format!("ws://{address}:{PORT}")
    }
}

/// Removing and choosing a computer again must not give it the old server's pending work.
fn fresh_id(kind: &str) -> String {
    format!("{kind}-{}", uuid::Uuid::new_v4().simple())
}

fn untouched_distribution(row: &Distribution) -> SavedMachine {
    let kind = Kind::Wsl {
        distribution: row.name.clone(),
        port: None,
    };
    let mut machine = SavedMachine::new(row.id.clone(), kind);
    machine.enabled = false;
    machine
}

fn is_saved(saved: &Saved, name: &str) -> bool {
    saved.machines.iter().any(
        |machine| matches!(&machine.kind, Kind::Wsl { distribution, .. } if distribution == name),
    )
}

fn kind_of(peer: &Peer) -> Kind {
    Kind::Tailscale {
        name: peer.name.clone(),
        address: peer.address.clone(),
        os: peer.os.clone(),
    }
}

fn saved_peer<'a>(saved: &'a Saved, name: &str) -> Option<&'a SavedMachine> {
    saved.machines.iter().find(
        |machine| matches!(&machine.kind, Kind::Tailscale { name: known, .. } if known == name),
    )
}

fn known(saved: &Saved, target: &SshTarget) -> Option<String> {
    let key = target.key();
    saved
        .machines
        .iter()
        .find_map(|machine| match &machine.kind {
            Kind::Ssh { target, .. } if target.key() == key => Some(if machine.label.is_empty() {
                target.alias.clone()
            } else {
                machine.label.clone()
            }),
            _ => None,
        })
}

pub(crate) async fn run(
    hub: Hub,
    mut work: mpsc::UnboundedReceiver<Job>,
    mut asked: mpsc::Receiver<PasswordPrompt>,
) {
    let hub = Rc::new(hub);
    let wanted: Vec<(String, SshTarget, Option<u16>)> = hub
        .state
        .borrow()
        .saved
        .machines
        .iter()
        .filter(|machine| machine.enabled)
        .filter_map(|machine| {
            let (target, port) = machine.kind.target()?;
            Some((machine.id.clone(), target, port))
        })
        .collect();
    for (id, target, port) in wanted {
        open(&hub, id, target, port);
    }
    spawn_local({
        let hub = hub.clone();
        async move { look_for_distributions(&hub).await }
    });
    loop {
        tokio::select! {
            job = work.recv() => match job {
                Some(job) => job(hub.clone()),
                None => break,
            },
            Some(prompt) = asked.recv() => put(&hub, prompt),
        }
    }
    hub.state.borrow_mut().links.clear();
    // Whatever does not close in time ends with the process.
    let _ = tokio::time::timeout(CLOSING, hub.ssh.close_all()).await;
}

/// Shows a question until it is answered or `ssh` no longer waits for it.
fn put(hub: &Rc<Hub>, mut asked: PasswordPrompt) {
    let (answer, answered) = oneshot::channel();
    let id = hub.with(|state| {
        state.asked += 1;
        state.prompts.push(Asked {
            prompt: Prompt {
                id: state.asked,
                destination: asked.destination.clone(),
                masked: is_secret(&asked.prompt),
                text: asked.prompt.clone(),
                attempt: asked.attempt,
            },
            answer,
        });
        state.asked
    });
    let hub = hub.clone();
    spawn_local(async move {
        let text = tokio::select! {
            text = answered => text.ok().flatten(),
            () = asked.abandoned() => {
                hub.with(|state| state.prompts.retain(|asked| asked.prompt.id != id));
                return;
            }
        };
        if let Some(text) = text {
            asked.answer(text);
        }
    });
}

/// A one-time code is used up once typed, so it may be read; everything else is hidden.
fn is_secret(question: &str) -> bool {
    let question = question.to_ascii_lowercase();
    let says = |words: &[&str]| words.iter().any(|word| question.contains(word));
    !says(&[
        "verification code",
        "one-time",
        "otp",
        "token code",
        "(yes/no",
    ])
}

/// Starts holding the way to a server open.
fn open(hub: &Rc<Hub>, id: String, target: SshTarget, port: Option<u16>) {
    let retry = Arc::new(Notify::new());
    let task = spawn_local(follow(hub.clone(), id.clone(), target, port, retry.clone()));
    hub.with(|state| {
        state.links.insert(
            id,
            Link {
                task: task.abort_handle(),
                generation: 0,
                retry,
                way: Way::Connecting,
                connection: None,
                managed: false,
                version: None,
                claude: Worker::Unknown,
            },
        )
    });
}

async fn follow(
    hub: Rc<Hub>,
    id: String,
    target: SshTarget,
    port: Option<u16>,
    retry: Arc<Notify>,
) {
    let explain = |error: &SshError| {
        let label = hub.find(&id).map_or_else(
            |_| target.alias.clone(),
            |saved| {
                if saved.label.is_empty() {
                    target.alias.clone()
                } else {
                    saved.label
                }
            },
        );
        diagnose(error, &target, &label)
    };
    if let Some(port) = port {
        hub.ssh.prefer_port(&target, port).await;
    }
    let mut failures = 0;
    loop {
        let error = match hub.ssh.connect(&target).await {
            Ok(connection) => {
                failures = 0;
                let local = connection.local_port();
                let mut states = connection.state();
                hub.link(&id, |link| {
                    link.connection = Some(connection);
                    link.claude = Worker::Unknown;
                });
                let ended = loop {
                    let state = states.borrow_and_update().clone();
                    match state {
                        TunnelState::Connected(server) => {
                            hub.with(|state| {
                                let Some(link) = state.links.get_mut(&id) else {
                                    return;
                                };
                                state.opened += 1;
                                link.generation = state.opened;
                                link.claude = Worker::Unknown;
                                link.way = Way::Open;
                                link.managed = server.managed();
                                link.version = server.version;
                            });
                            remember_port(&hub, &id, local);
                        }
                        TunnelState::Reconnecting { attempt, error } => {
                            let diagnosis = explain(&error);
                            hub.link(&id, |link| {
                                link.claude = Worker::Unknown;
                                link.way = Way::Reconnecting {
                                    attempt,
                                    retry_at: None,
                                    diagnosis,
                                };
                            });
                        }
                        TunnelState::Failed(error) => break Some(error),
                        TunnelState::Closed => break None,
                    }
                    if states.changed().await.is_err() {
                        break None;
                    }
                };
                match ended {
                    Some(error) => error,
                    None => continue,
                }
            }
            Err(error) => error,
        };
        hub.link(&id, |link| {
            link.connection = None;
            link.claude = Worker::Unknown;
        });
        // Reads the state, which `link` holds while it changes it.
        let diagnosis = explain(&error);
        if error.is_permanent() {
            hub.link(&id, |link| link.way = Way::Failed(diagnosis));
            retry.notified().await;
            failures = 0;
        } else {
            failures += 1;
            let pause = Duration::from_secs(2)
                .saturating_mul(1 << failures.min(5))
                .min(MAX_PAUSE);
            let millis = u64::try_from(pause.as_millis()).unwrap_or(u64::MAX);
            hub.link(&id, |link| {
                link.way = Way::Reconnecting {
                    attempt: failures,
                    retry_at: Some(now() + millis),
                    diagnosis,
                };
            });
            tokio::select! {
                () = tokio::time::sleep(pause) => {}
                () = retry.notified() => failures = 0,
            }
        }
        hub.link(&id, |link| link.way = Way::Connecting);
    }
}

/// Addresses kept for this server, such as those of pictures, stay valid across restarts.
fn remember_port(hub: &Rc<Hub>, id: &str, local: u16) {
    let mut state = hub.state.borrow_mut();
    let Some(machine) = state
        .saved
        .machines
        .iter_mut()
        .find(|m| m.id == id && m.enabled)
    else {
        return;
    };
    match &mut machine.kind {
        Kind::Ssh { port, .. } | Kind::Wsl { port, .. } if *port != Some(local) => {
            *port = Some(local);
        }
        _ => return,
    }
    if !hub.port_waiting.replace(true) {
        let hub = hub.clone();
        spawn_local(async move {
            // Without the hint the next start only uses another port.
            let _ = hub.write(true).await;
        });
    }
}

/// Runs `work` so that `cancel_probe` can end it.
async fn cancellable<T: 'static>(
    hub: &Hub,
    work: impl Future<Output = Result<T, MachineError>> + 'static,
) -> Result<T, MachineError> {
    hub.cancel_probe();
    let task = spawn_local(work);
    hub.state.borrow_mut().probing = Some(task.abort_handle());
    task.await.unwrap_or(Err(MachineError::Cancelled))
}

/// Starts none of them.
async fn look_for_distributions(hub: &Hub) {
    if !hub.wsl {
        return;
    }
    let found = vanish_ssh::distributions().await;
    hub.with(|state| {
        state.distributions = found
            .into_iter()
            .map(|name| {
                let id = state
                    .distributions
                    .iter()
                    .find(|old| old.name == name)
                    .map_or_else(|| fresh_id("wsl"), |row| row.id.clone());
                Distribution { id, name }
            })
            .collect();
    });
}

pub(crate) async fn refresh(hub: Rc<Hub>) -> Result<(), MachineError> {
    if let Some(error) = &hub.state.borrow().error {
        return Err(MachineError::Read(error.clone()));
    }
    look_for_distributions(&hub).await;
    let tailnet = tailnet::look(hub.tailscale.as_deref(), Some(PORT))
        .await
        .unwrap_or(Tailnet::Off);
    let peers = match &tailnet {
        Tailnet::On { peers, .. } => peers.clone(),
        Tailnet::Missing | Tailnet::Off => Vec::new(),
    };
    let asked: Vec<_> = peers
        .into_iter()
        .map(|peer| {
            spawn_local(async move {
                let environment = if peer.online {
                    environment::ask(&peer.address, PORT).await
                } else {
                    None
                };
                Seen {
                    id: fresh_id("tailscale"),
                    peer,
                    environment,
                }
            })
        })
        .collect();
    let mut seen = Vec::with_capacity(asked.len());
    for answer in asked {
        seen.extend(answer.await);
    }
    let moved = hub.with(|state| {
        let mut moved = false;
        for seen in &mut seen {
            if let Some(prior) = state
                .seen
                .iter()
                .find(|old| old.peer.name == seen.peer.name)
            {
                seen.id.clone_from(&prior.id);
            }
            for machine in &mut state.saved.machines {
                if let Kind::Tailscale { name, address, .. } = &mut machine.kind
                    && *name == seen.peer.name
                    && *address != seen.peer.address
                {
                    address.clone_from(&seen.peer.address);
                    moved = true;
                }
            }
        }
        state.tailnet = Some(tailnet);
        state.seen = seen;
        moved
    });
    if moved { hub.save().await } else { Ok(()) }
}

pub(crate) async fn hosts(hub: Rc<Hub>) -> Result<Vec<DiscoveredHost>, MachineError> {
    let Some(home) = hub.home.clone() else {
        return Ok(Vec::new());
    };
    let hosts = spawn_blocking(move || vanish_ssh::discover_hosts(&home)).await;
    Ok(hosts.map_err(|_| MachineError::Cancelled)??)
}

pub(crate) async fn probe(hub: Rc<Hub>, target: SshTarget) -> Result<Found, MachineError> {
    let work = {
        let hub = hub.clone();
        async move {
            let same_as = known(&hub.state.borrow().saved, &target);
            let found = hub.ssh.test(&target).await?;
            let resolved = hub.ssh.resolve(&target.alias).await;
            Ok(Found {
                address: SshTarget {
                    username: target.username.clone().or(resolved.username),
                    port: target.port.or(resolved.port),
                    hostname: resolved.hostname,
                    alias: target.alias.clone(),
                    wsl: false,
                }
                .to_string(),
                platform: match found.platform {
                    Platform::LinuxX64 => "Linux, x64",
                    Platform::LinuxArm64 => "Linux, ARM64",
                },
                running: found.server.is_some(),
                installed: found.installed,
                same_as,
            })
        }
    };
    cancellable(&hub, work).await
}

pub(crate) async fn add_ssh(
    hub: Rc<Hub>,
    target: SshTarget,
    label: String,
) -> Result<String, MachineError> {
    if let Some(label) = known(&hub.state.borrow().saved, &target) {
        return Err(MachineError::Known(label));
    }
    let work = {
        let (hub, target) = (hub.clone(), target.clone());
        async move { Ok(hub.ssh.connect(&target).await?) }
    };
    let connection = cancellable(&hub, work).await?;
    let port = Some(connection.local_port());
    let id = fresh_id("ssh");
    let mut machine = SavedMachine::new(
        id.clone(),
        Kind::Ssh {
            target: target.clone(),
            port,
        },
    );
    label.trim().clone_into(&mut machine.label);
    hub.with(|state| state.saved.machines.push(machine));
    // Takes over the tunnel that is open already.
    open(&hub, id.clone(), target, port);
    hub.save().await?;
    Ok(id)
}

/// Whether two targets mean one server. What one of them leaves open is decided by ssh's config,
/// so under the same name it does not make them different.
fn same_server(a: &SshTarget, b: &SshTarget) -> bool {
    if a.host().eq_ignore_ascii_case(b.host()) {
        return a
            .username
            .as_ref()
            .zip(b.username.as_ref())
            .is_none_or(|(a, b)| a == b)
            && a.port.zip(b.port).is_none_or(|(a, b)| a == b);
    }
    a.hostname.eq_ignore_ascii_case(&b.hostname)
        && a.username == b.username
        && a.port.unwrap_or(22) == b.port.unwrap_or(22)
}

pub(crate) async fn save_ssh(
    hub: Rc<Hub>,
    mut target: SshTarget,
    label: String,
) -> Result<(String, bool), MachineError> {
    let named = hosts(hub.clone()).await.unwrap_or_default();
    let configured = named
        .iter()
        .any(|host| host.source == HostSource::SshConfig && host.target.alias == target.alias);
    if !configured {
        target.alias.clone_from(&target.hostname);
    }
    let known = hub
        .state
        .borrow()
        .saved
        .machines
        .iter()
        .find_map(|machine| {
            let Kind::Ssh { target: known, .. } = &machine.kind else {
                return None;
            };
            same_server(known, &target).then(|| machine.id.clone())
        });
    if let Some(id) = known {
        return Ok((id, false));
    }
    let id = fresh_id("ssh");
    let mut machine = SavedMachine::new(id.clone(), Kind::Ssh { target, port: None });
    machine.enabled = false;
    label.trim().clone_into(&mut machine.label);
    hub.with(|state| state.saved.machines.push(machine));
    hub.save().await?;
    Ok((id, true))
}

/// Changes what is kept about a computer; one that Tailscale found is kept from then on.
pub(crate) async fn change(
    hub: Rc<Hub>,
    id: String,
    change: impl FnOnce(&mut SavedMachine),
) -> Result<(), MachineError> {
    let mut machine = hub.find(&id)?;
    change(&mut machine);
    hub.with(
        |state| match state.saved.machines.iter_mut().find(|known| known.id == id) {
            Some(known) => *known = machine,
            None => state.saved.machines.push(machine),
        },
    );
    hub.save().await
}

pub(crate) async fn set_enabled(
    hub: Rc<Hub>,
    id: String,
    enabled: bool,
) -> Result<(), MachineError> {
    if !enabled {
        let mut state = hub.state.borrow_mut();
        state.updates.cancel(&id);
        state.links.remove(&id);
    }
    let saved = change(hub.clone(), id.clone(), move |machine| {
        // This computer is always there.
        machine.enabled = enabled || machine.id == LOCAL;
    })
    .await;
    let Ok(machine) = hub.find(&id) else {
        return saved;
    };
    if machine.enabled != enabled {
        return saved;
    }
    let Some((target, port)) = machine.kind.target() else {
        return saved;
    };
    if enabled {
        if saved.is_ok() && !hub.state.borrow().links.contains_key(&id) {
            open(&hub, id, target, port);
        }
    } else {
        hub.ssh.disconnect(&target).await;
    }
    saved
}

pub(crate) async fn remember_environment(
    hub: Rc<Hub>,
    id: String,
    environment: String,
) -> Result<(), MachineError> {
    let changed = hub.with(|state| {
        let machine = state.saved.machines.iter_mut().find(|machine| {
            machine.id == id && machine.enabled && machine.environment_id.is_none()
        })?;
        machine.environment_id = Some(environment);
        Some(())
    });
    if changed.is_some() {
        hub.save().await
    } else {
        Ok(())
    }
}

pub(crate) async fn set_load_balancing(hub: Rc<Hub>, enabled: bool) -> Result<(), MachineError> {
    hub.with(|state| state.saved.load_balancing = enabled);
    hub.save().await
}

pub(crate) async fn ensure_claude(
    hub: Rc<Hub>,
    id: String,
    retry: bool,
) -> Result<bool, MachineError> {
    let target = hub.target(&id)?;
    let Some(stopped) = hub
        .state
        .borrow_mut()
        .links
        .get_mut(&id)
        .filter(|link| link.managed && link.way == Way::Open)
        .and_then(|link| link.claude.begin(retry))
    else {
        return Ok(false);
    };
    let sending = || hub.link(&id, |link| link.claude.sending_now());
    let files = tokio::select! {
        biased;
        _ = stopped => return Ok(false),
        result = hub.ssh.ensure_claude(&target, sending) => result,
    };
    hub.link(&id, |link| link.claude.finish(files.is_ok()));
    Ok(files? == ClaudeFiles::Sent)
}

pub(crate) async fn update(hub: Rc<Hub>, id: String) -> Result<(), MachineError> {
    let target = hub.target(&id)?;
    let enabled = || {
        hub.find(&id).is_ok_and(|machine| {
            machine.enabled
                && machine
                    .kind
                    .target()
                    .is_some_and(|(current, _)| current == target)
        })
    };
    if !enabled() || !hub.state.borrow().links.contains_key(&id) {
        return Err(MachineError::Cancelled);
    }
    let mut update = hub.state.borrow_mut().updates.start(&id)?;
    let prepared = update.prepare(hub.ssh.prepare_update(&target)).await?;
    if !update.current() {
        return Err(MachineError::Cancelled);
    }
    if prepared.is_err() || !enabled() {
        hub.state.borrow_mut().updates.cancel(&id);
        prepared?;
        return Err(MachineError::Cancelled);
    }
    hub.with(|state| state.links.remove(&id));
    let stopped = hub.ssh.stop(&target).await;
    if !update.current() {
        return Err(MachineError::Cancelled);
    }
    hub.state.borrow_mut().updates.cancel(&id);
    if enabled() && !hub.state.borrow().links.contains_key(&id) {
        open(&hub, id, target, None);
    }
    stopped?;
    Ok(())
}

pub(crate) async fn end(hub: Rc<Hub>, id: String) -> Result<(), MachineError> {
    let target = hub.target(&id)?;
    hub.state.borrow_mut().updates.cancel(&id);
    hub.with(|state| state.links.remove(&id));
    hub.ssh.stop(&target).await?;
    Ok(())
}

pub(crate) async fn stop(hub: Rc<Hub>, id: String) -> Result<(), MachineError> {
    end(hub.clone(), id.clone()).await?;
    change(hub, id, |machine| machine.enabled = false).await
}

pub(crate) async fn remove(hub: Rc<Hub>, id: String, uninstall: bool) -> Result<(), MachineError> {
    let machine = hub.find(&id)?;
    if machine.id == LOCAL {
        return Err(MachineError::NotSsh);
    }
    hub.state.borrow_mut().updates.cancel(&id);
    if let Some((target, _)) = machine.kind.target() {
        if uninstall {
            // Before anything is forgotten: when it fails the server stays in the list.
            hub.ssh.remove(&target).await?;
        } else {
            hub.ssh.disconnect(&target).await;
        }
    }
    hub.with(|state| {
        state.links.remove(&id);
        state.saved.machines.retain(|machine| machine.id != id);
        if let Some(row) = state.distributions.iter_mut().find(|row| row.id == id) {
            row.id = fresh_id("wsl");
        }
        if let Some(row) = state.seen.iter_mut().find(|row| row.id == id) {
            row.id = fresh_id("tailscale");
        }
    });
    hub.save().await
}
