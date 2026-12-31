//! The computers the app works with: this one, others over Tailscale and servers over SSH.
//! `vanish-machines` keeps them and opens the ways; here each way becomes a server of the client,
//! and how the way and the connection stand becomes one row for the settings.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use nsh_core::prelude::*;
use tokio::sync::Notify;
use vanish_client::composer::Placement;
use vanish_client::contracts::{
    ClientServerSettingsPatch, EnvironmentMachineKind, ServerRefreshProvidersInput,
    ServerUpdateSettingsInput, methods,
};
use vanish_client::{
    Client, ConnectionStatus, Phase, ServerChanges, ServerConfig, ServerKey, ServerTarget,
};
use vanish_machines as machines;
use vanish_machines::{HopResult, SshTarget, TailscalePhase, Way};

use crate::connections;
use crate::live::{self, LiveValue};
use crate::server::local_key;

#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum MachineKind {
    Local,
    Tailscale,
    Ssh,
    /// A WSL distribution of this computer; the address is its name.
    Wsl,
}

#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum MachinePhase {
    Off,
    Connecting,
    Connected,
    Reconnecting,
    Failed,
    Offline,
}

#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum MachineHopResult {
    Ok,
    Failed,
    Unchecked,
}

/// One step on the way to a computer.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct MachineHop {
    pub label: String,
    pub result: MachineHopResult,
}

#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct MachineFact {
    pub label: String,
    pub value: String,
}

/// What went wrong on the way, in the order it was tried, and what to do.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct MachineDiagnosis {
    pub headline: String,
    pub hops: Vec<MachineHop>,
    pub steps: Vec<String>,
    pub facts: Vec<MachineFact>,
}

/// A computer the app works with.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct Machine {
    /// Names this computer in the saved list. Its local server can be replaced.
    pub id: String,
    pub kind: MachineKind,
    pub label: String,
    /// For this computer the name its other devices show, once its server said it.
    pub address: String,
    pub enabled: bool,
    pub pinned: bool,
    pub phase: MachinePhase,
    /// What is being done right now.
    pub activity: Option<String>,
    pub attempt: u32,
    /// Milliseconds since 1970.
    pub retry_at: Option<f64>,
    pub diagnosis: Option<MachineDiagnosis>,
    /// A different local server that the owner can explicitly choose.
    pub replacement: Option<String>,
    pub version: Option<String>,
    /// Older than this app, which can put the new one there.
    pub update_available: bool,
    /// This app put Vanish there and can stop and remove it.
    pub managed: bool,
    /// What to do on a computer where Vanish was not found.
    pub hint: Option<String>,
    /// 100 preferred, 50 normal, 25 less often, 0 only by hand.
    pub weight: u32,
    /// What the owner chose to see it as: `server`, `cloud`, `linux`, `desktop`, `laptop`,
    /// `mac-mini` or `mac-studio`.
    pub icon: Option<String>,
    /// The same, as its server sees the computer. None while it cannot say.
    pub seen_as: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum MachineTailscalePhase {
    On,
    Off,
    Missing,
}

/// A question of the ssh program. The answer goes to it and is not kept by the app.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct MachinePrompt {
    pub id: String,
    pub destination: String,
    /// As ssh words it.
    pub prompt: String,
    pub masked: bool,
    /// 2 or more: the last answer was wrong.
    pub attempt: u32,
}

/// Everything the page about computers shows.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct MachineList {
    pub machines: Vec<Machine>,
    /// None until `refresh` asked for the first time.
    pub tailscale: Option<MachineTailscalePhase>,
    /// This computer's name in the tailnet.
    pub tailscale_name: Option<String>,
    pub load_balancing: bool,
    pub prompts: Vec<MachinePrompt>,
    /// The address of Vanish's tools for other programs on this computer.
    pub mcp_url: Option<String>,
    /// Why the list could not be read.
    pub error: Option<String>,
}

/// A server named in the user's ssh config or known hosts.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SshHost {
    pub alias: String,
    pub hostname: String,
    pub username: Option<String>,
    pub port: Option<u32>,
    /// From known hosts; otherwise from the config.
    pub known_host: bool,
}

/// What is on an SSH server.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SshProbe {
    pub address: String,
    pub platform: String,
    /// The version of the server that lies there, running or not.
    pub installed: Option<String>,
    pub running: bool,
    /// The label of the computer in the list that this one is.
    pub same_as: Option<String>,
}

/// A server that `save` was asked to keep.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SavedSsh {
    /// False: the same server was in the list already, and nothing changed.
    pub added: bool,
}

thread_local! {
    static MACHINES: RefCell<Option<Rc<machines::Machines>>> = const { RefCell::new(None) };
    static WOKEN: Arc<Notify> = Arc::default();
    /// Why there are none, as text for the user.
    static FAILED: RefCell<Option<String>> = const { RefCell::new(None) };
    static SHOWN: LiveValue<MachineList> = LiveValue::new(
        |changes| {
            let touched = |server: &ServerChanges| server.connection || server.config;
            changes.server_list || changes.servers.values().any(touched)
        },
        read,
    );
}

fn beside(path: &[&str]) -> Option<PathBuf> {
    let mut found = std::env::current_exe().ok()?.parent()?.join("server");
    found.extend(path);
    found.is_file().then_some(found)
}

pub(crate) fn deployment_index() -> Option<PathBuf> {
    beside(&["deployment"])
}

fn fail(why: String) {
    eprintln!("vanish: other computers cannot be used: {why}");
    FAILED.with(|failed| failed.replace(Some(why)));
}

/// The manager reads the list on its thread. Its first change wakes `run` even if it is still starting.
pub fn start(folder: Option<PathBuf>) {
    let Some(folder) = folder else {
        return fail("This account has no folder for the data of apps.".to_owned());
    };
    let woken = WOKEN.with(Arc::clone);
    let askpass = std::env::var_os("VANISH_SSH_ASKPASS_BIN")
        .map(PathBuf::from)
        .or_else(|| {
            beside(&[if cfg!(windows) {
                "vanish-ssh-askpass.exe"
            } else {
                "vanish-ssh-askpass"
            }])
        });
    let deployment = deployment_index()
        .and_then(|index| {
            let cache = crate::folder(nsh_core::cache_dir()).unwrap_or_else(|| folder.clone());
            Some(machines::Deployment::new(
                index,
                crate::server::bundled_program()?,
                cache.join("deployments"),
            ))
        })
        .or_else(|| beside(&["checksums"]).map(machines::Deployment::offline));
    let tailscale = machines::tailscale_program();
    let started = machines::Machines::start(machines::Options {
        file: folder.join("computers.json"),
        binaries: machines::ServerBinaries {
            version: vanish_client::VERSION.to_owned(),
            linux_x64: beside(&["linux-x64", "vanish"]),
            linux_arm64: beside(&["linux-arm64", "vanish"]),
        },
        ssh: machines::SshOptions {
            deployment,
            ..machines::SshOptions::default()
        },
        askpass,
        home: std::env::home_dir(),
        // Whoever must not see the owner's tailnet leaves out their distributions too.
        wsl: tailscale.is_some(),
        tailscale,
        on_change: Box::new(move || woken.notify_one()),
    });
    match started {
        Ok(started) => {
            MACHINES.with(|slot| slot.replace(Some(Rc::new(started))));
        }
        Err(error) => fail(error.to_string()),
    }
}

/// Without other computers, because the app was told which server to use.
pub fn do_without() {
    let why = "This app was started with VANISH_SERVER and uses only that server.";
    FAILED.with(|failed| failed.replace(Some(why.to_owned())));
}

/// Closes the ways. The servers at their ends keep running.
pub fn stop() {
    drop(MACHINES.with(RefCell::take));
    WOKEN.with(|woken| woken.notify_one());
}

/// The computer slept.
pub fn resumed() {
    if let Some(all) = all() {
        all.resumed();
    }
}

/// Keeps the client's servers in step, until `stop`.
pub async fn run() {
    let woken = WOKEN.with(Arc::clone);
    let _tunnels = live::listen(|client, changes| {
        let Some(all) = all() else { return };
        for (key, server) in &changes.servers {
            let lost = || {
                client
                    .connection(key)
                    .is_some_and(|status| status.phase == Phase::Reconnecting)
            };
            if server.connection && key.as_str() != local_key() && lost() {
                all.check(key.to_string());
            }
            if key.as_str() == local_key() || !(server.config || server.connection) {
                continue;
            }
            let Some(current) = client
                .server(key)
                .filter(|s| s.connection.phase == Phase::Connected)
            else {
                continue;
            };
            if let Some(config) = &current.config
                && all
                    .snapshot()
                    .machines
                    .iter()
                    .any(|m| m.id == key.as_str() && m.environment_id.is_none())
            {
                let keep = all.remember_environment(
                    key.to_string(),
                    config.environment.environment_id.to_string(),
                );
                live::keep_running(async move {
                    if let Err(error) = keep.await {
                        eprintln!("vanish: could not save the computer identity: {error}");
                    }
                });
            }
            if uses_claude(client, key) {
                let setup = ensure_claude(all.clone(), key.clone(), false);
                live::keep_running(async move {
                    if let Err(error) = setup.await {
                        eprintln!("vanish: Claude was not set up on a server: {error}");
                    }
                });
            }
        }
    });
    while all().is_some() {
        woken.notified().await;
        settle();
        SHOWN.with(LiveValue::refresh);
    }
}

fn uses_claude(client: &Client, server: &ServerKey) -> bool {
    let Some(config) = client
        .server(server)
        .and_then(|server| server.config.clone())
    else {
        return false;
    };
    config.providers.iter().any(|account| {
        account.driver.as_str() == "claudeAgent" && account.enabled && account.installed
    })
}

/// What Claude needs is too big to send to every server at once.
async fn ensure_claude(
    all: Rc<machines::Machines>,
    server: ServerKey,
    retry: bool,
) -> Result<(), String> {
    let sent = all.ensure_claude(server.to_string(), retry);
    drop(all);
    match sent.await {
        Ok(true) => {}
        Ok(false) | Err(machines::MachineError::NotSsh) => return Ok(()),
        Err(error) => return Err(error.to_string()),
    }
    let input = ServerRefreshProvidersInput {
        fresh: Some(true),
        ..ServerRefreshProvidersInput::default()
    };
    live::command(|client| client.call::<methods::ServerRefreshProviders>(server, &input)).await?;
    Ok(())
}

fn all() -> Option<Rc<machines::Machines>> {
    MACHINES.with(|slot| slot.borrow().clone())
}

fn server_id(machine: &str) -> &str {
    if machine == machines::LOCAL {
        local_key()
    } else {
        machine
    }
}

/// How much of the new chats each computer gets, while Vanish chooses it; `None` when the user does.
pub fn shares() -> Option<HashMap<ServerKey, Placement>> {
    let list = all()?.snapshot();
    let share = |machine: &machines::Machine| {
        let id = server_id(&machine.id);
        let host = if machine.kind == machines::MachineKind::Wsl {
            local_key()
        } else {
            id
        };
        (
            ServerKey::new(id),
            Placement {
                host: ServerKey::new(host),
                share: machine.weight,
            },
        )
    };
    list.load_balancing
        .then(|| list.machines.iter().map(share).collect())
}

/// The distributions of this computer that are connected to a server which this app can end, as id
/// and name.
pub fn distributions() -> Vec<(String, String)> {
    let Some(all) = all() else {
        return Vec::new();
    };
    let list = all.snapshot();
    let ours = |machine: &&machines::Machine| {
        machine.kind == machines::MachineKind::Wsl && machine.managed && machine.way == Way::Open
    };
    let named = |machine: &machines::Machine| (machine.id.clone(), machine.label.clone());
    list.machines.iter().filter(ours).map(named).collect()
}

/// Makes the client's servers those that there is a way to.
fn settle() {
    let (Some(all), Some(client)) = (all(), live::client()) else {
        return;
    };
    let list = all.snapshot();
    // Nothing is known until the manager has read the saved list, which always includes LOCAL.
    if list.machines.is_empty() {
        return;
    }
    let targets = list
        .machines
        .iter()
        .filter(|machine| machine.id != machines::LOCAL && machine.enabled)
        .map(|machine| {
            // Its list of the last run shows while the way is opened.
            let mut target = ServerTarget::new(
                ServerKey::new(&machine.id),
                &machine.label,
                machine.url.clone().unwrap_or_default(),
            );
            target.environment_id.clone_from(&machine.environment_id);
            target.link_generation = machine.link_generation;
            target
        })
        .collect();
    client.set_remote_servers(targets);
}

impl From<&machines::Diagnosis> for MachineDiagnosis {
    fn from(from: &machines::Diagnosis) -> Self {
        Self {
            headline: from.headline.clone(),
            hops: from
                .hops
                .iter()
                .map(|hop| MachineHop {
                    label: hop.label.clone(),
                    result: match hop.result {
                        HopResult::Ok => MachineHopResult::Ok,
                        HopResult::Failed => MachineHopResult::Failed,
                        HopResult::Unchecked => MachineHopResult::Unchecked,
                    },
                })
                .collect(),
            steps: from.steps.clone(),
            facts: from
                .facts
                .iter()
                .map(|(label, value)| MachineFact {
                    label: label.clone(),
                    value: value.clone(),
                })
                .collect(),
        }
    }
}

/// How the whole way stands: the way to the computer, then the connection to its server.
struct Standing {
    phase: MachinePhase,
    activity: Option<String>,
    attempt: u32,
    retry_at: Option<f64>,
    diagnosis: Option<MachineDiagnosis>,
}

impl Standing {
    fn plain(phase: MachinePhase) -> Self {
        Self {
            phase,
            activity: None,
            attempt: 0,
            retry_at: None,
            diagnosis: None,
        }
    }
}

fn standing(machine: &machines::Machine, connection: Option<&ConnectionStatus>) -> Standing {
    match &machine.way {
        Way::Off => Standing::plain(MachinePhase::Off),
        Way::Offline => Standing::plain(MachinePhase::Offline),
        Way::Connecting => Standing {
            activity: Some(
                match machine.kind {
                    machines::MachineKind::Wsl => "Starting Vanish there…",
                    _ => "Connecting over SSH…",
                }
                .to_owned(),
            ),
            ..Standing::plain(MachinePhase::Connecting)
        },
        Way::Reconnecting {
            attempt,
            retry_at,
            diagnosis,
        } => Standing {
            attempt: *attempt,
            #[expect(
                clippy::cast_precision_loss,
                reason = "a time in JavaScript is a double"
            )]
            retry_at: retry_at.map(|at| at as f64),
            diagnosis: Some(diagnosis.into()),
            ..Standing::plain(MachinePhase::Reconnecting)
        },
        Way::Failed(diagnosis) => Standing {
            diagnosis: Some(diagnosis.into()),
            ..Standing::plain(MachinePhase::Failed)
        },
        Way::Open => {
            connection.map_or_else(|| Standing::plain(MachinePhase::Connecting), connected)
        }
    }
}

fn connected(status: &ConnectionStatus) -> Standing {
    let phase = match status.phase {
        Phase::Connected => return Standing::plain(MachinePhase::Connected),
        Phase::Available | Phase::Connecting => MachinePhase::Connecting,
        Phase::Offline => MachinePhase::Offline,
        Phase::Reconnecting => MachinePhase::Reconnecting,
        Phase::Error | Phase::Unsupported => MachinePhase::Failed,
    };
    Standing {
        phase,
        activity: None,
        attempt: status.attempt,
        retry_at: status
            .retry_at
            .and_then(|at| at.duration_since(UNIX_EPOCH).ok())
            .map(|at| (at.as_secs_f64() * 1000.0).round()),
        diagnosis: status.failure.as_ref().map(|failure| MachineDiagnosis {
            headline: failure.message.clone(),
            hops: Vec::new(),
            steps: Vec::new(),
            facts: Vec::new(),
        }),
    }
}

/// What a server calls its computer. The description of the server is as old as the connection.
fn server_name(config: &ServerConfig) -> String {
    match config.settings.environment_name.trim() {
        "" => config.environment.label.clone(),
        chosen => chosen.to_owned(),
    }
}

async fn save_settings(id: String, patch: ClientServerSettingsPatch) -> Result<(), String> {
    let input = ServerUpdateSettingsInput {
        patch,
        provider_instance_mutation: None,
    };
    let key = ServerKey::new(id);
    live::command(|client| client.call::<methods::ServerUpdateSettings>(key, &input)).await?;
    Ok(())
}

fn read(client: &Client) -> MachineList {
    let Some(all) = all() else {
        return MachineList {
            error: FAILED.with(|failed| failed.borrow().clone()),
            ..MachineList::default()
        };
    };
    let list = all.snapshot();
    let rows = list.machines.iter().map(|machine| {
        let key = ServerKey::new(server_id(&machine.id));
        let status = client.connection(&key);
        let standing = standing(machine, status.as_ref());
        let replacement = status
            .filter(|s| machine.kind == machines::MachineKind::Local && s.phase == Phase::Error)
            .and_then(|s| s.failure?.replacement);
        let config = client.server(&key).and_then(|server| server.config.clone());
        let icon = |of: fn(&ServerConfig) -> Option<EnvironmentMachineKind>| {
            Some(of(config.as_ref()?)?.to_string())
        };
        let current = vanish_client::VERSION;
        Machine {
            id: machine.id.clone(),
            kind: match machine.kind {
                machines::MachineKind::Local => MachineKind::Local,
                machines::MachineKind::Tailscale => MachineKind::Tailscale,
                machines::MachineKind::Ssh => MachineKind::Ssh,
                machines::MachineKind::Wsl => MachineKind::Wsl,
            },
            label: machine.label.clone(),
            address: match machine.kind {
                machines::MachineKind::Local => {
                    config.as_deref().map_or_else(String::new, server_name)
                }
                _ => machine.address.clone(),
            },
            enabled: machine.enabled,
            pinned: machine.pinned,
            phase: standing.phase,
            activity: standing.activity.or_else(|| {
                machine
                    .sending_claude
                    .then(|| "Setting up Claude there…".to_owned())
            }),
            attempt: standing.attempt,
            retry_at: standing.retry_at,
            diagnosis: standing.diagnosis,
            replacement,
            update_available: config.as_deref().is_some_and(connections::can_update)
                || machine.managed
                    && machine
                        .version
                        .as_deref()
                        .is_some_and(|version| crate::server::is_older(version, current)),
            version: machine.version.clone(),
            managed: machine.managed,
            hint: if machine.retry_claude
                && standing.phase == MachinePhase::Connected
                && uses_claude(client, &key)
            {
                Some(
                    "Connected. Claude setup failed. Choose Try now in the menu to retry."
                        .to_owned(),
                )
            } else {
                (machine.has_vanish == Some(false) && !machine.enabled && machine.way == Way::Off)
                    .then(|| "Vanish does not run there. Start it on that computer.".to_owned())
            },
            weight: u32::from(machine.weight),
            icon: icon(|config| config.settings.environment_icon),
            seen_as: icon(|config| config.environment.platform.machine),
        }
    });
    let local = client.server(&ServerKey::new(local_key()));
    MachineList {
        machines: rows.collect(),
        tailscale: list.tailscale.as_ref().map(|(phase, _)| match phase {
            TailscalePhase::On => MachineTailscalePhase::On,
            TailscalePhase::Off => MachineTailscalePhase::Off,
            TailscalePhase::Missing => MachineTailscalePhase::Missing,
        }),
        tailscale_name: list.tailscale.as_ref().and_then(|(_, name)| name.clone()),
        load_balancing: list.load_balancing,
        prompts: list
            .prompts
            .iter()
            .map(|prompt| MachinePrompt {
                id: prompt.id.to_string(),
                destination: prompt.destination.clone(),
                prompt: prompt.text.clone(),
                masked: prompt.masked,
                attempt: prompt.attempt,
            })
            .collect(),
        mcp_url: local.and_then(|local| Some(format!("http{}/mcp", local.url.strip_prefix("ws")?))),
        error: list.error.clone(),
    }
}

async fn ask<T>(ask: impl FnOnce(&machines::Machines) -> machines::Answer<T>) -> Result<T, String> {
    let Some(all) = all() else {
        let failed = FAILED.with(|failed| failed.borrow().clone());
        return Err(
            failed.unwrap_or_else(|| "Other computers cannot be used right now.".to_owned())
        );
    };
    let answer = ask(&all);
    drop(all);
    answer.await.map_err(|error| error.to_string())
}

fn target(host: &str, username: &str, port: &str) -> Result<SshTarget, String> {
    SshTarget::parse(host, username, port).map_err(|error| error.to_string())
}

/// The computers the app works with.
#[module]
pub struct Machines;

#[module]
impl Machines {
    /// All of them and what is asked about them.
    pub fn now() -> MachineList {
        SHOWN.with(LiveValue::now)
    }

    /// Hears every later state.
    pub fn on_change(#[args(list)] listener: Callback<MachineList>) -> Stop {
        SHOWN.with(|shown| shown.on_change(listener))
    }

    /// Asks Tailscale for the owner's computers and each of them for Vanish.
    pub async fn refresh() -> Result<(), String> {
        ask(machines::Machines::refresh).await
    }

    /// The servers ssh knows.
    pub async fn hosts() -> Result<Vec<SshHost>, String> {
        let hosts = ask(machines::Machines::hosts).await?;
        Ok(hosts
            .into_iter()
            .map(|host| SshHost {
                alias: host.target.alias,
                hostname: host.target.hostname,
                username: host.target.username,
                port: host.target.port.map(u32::from),
                known_host: host.source == machines::HostSource::KnownHosts,
            })
            .collect())
    }

    /// Signs in over ssh and looks, without changing anything there.
    pub async fn probe(host: String, username: String, port: String) -> Result<SshProbe, String> {
        let target = target(&host, &username, &port)?;
        let found = ask(|all| all.probe(target)).await?;
        Ok(SshProbe {
            address: found.address,
            platform: found.platform.to_owned(),
            installed: found.installed,
            running: found.running,
            same_as: found.same_as,
        })
    }

    /// Gives up a running `probe` or `addSsh`.
    pub fn cancel_probe() {
        if let Some(all) = all() {
            all.cancel_probe();
        }
    }

    /// Puts Vanish there if needed, starts it and connects. Gives the id of the new computer.
    pub async fn add_ssh(
        host: String,
        username: String,
        port: String,
        label: String,
    ) -> Result<String, String> {
        let target = target(&host, &username, &port)?;
        ask(|all| all.add_ssh(target, label)).await
    }

    /// Keeps a server without connecting to it: it is off until the user switches it on. The
    /// `alias` counts only when ssh's config knows it.
    pub async fn save(
        alias: String,
        hostname: String,
        username: String,
        port: String,
        label: String,
    ) -> Result<SavedSsh, String> {
        let host = if hostname.trim().is_empty() {
            &alias
        } else {
            &hostname
        };
        let mut target = target(host, &username, &port)?;
        if !alias.trim().is_empty() {
            alias.trim().clone_into(&mut target.alias);
        }
        let (_, added) = ask(|all| all.save_ssh(target, label)).await?;
        Ok(SavedSsh { added })
    }

    /// Off: no connection, and its projects and chats are not shown.
    pub async fn set_enabled(id: String, enabled: bool) -> Result<(), String> {
        ask(|all| all.set_enabled(id, enabled)).await
    }

    /// At the top of the list, or among the others again.
    pub async fn set_pinned(id: String, pinned: bool) -> Result<(), String> {
        ask(|all| all.set_pinned(id, pinned)).await
    }

    /// An empty label brings back the computer's own name.
    pub async fn rename(id: String, label: String) -> Result<(), String> {
        ask(|all| all.rename(id, label)).await
    }

    /// Names this computer for all the owner's devices. No name brings back its own.
    pub async fn rename_this(name: String) -> Result<(), String> {
        let patch = ClientServerSettingsPatch {
            environment_name: Some(name.trim().to_owned()),
            ..ClientServerSettingsPatch::default()
        };
        save_settings(local_key().to_owned(), patch).await
    }

    /// Shows it as another kind of computer, on all the owner's devices. None: as it sees itself.
    pub async fn set_icon(id: String, icon: Option<String>) -> Result<(), String> {
        let icon = icon
            .map(|icon| icon.parse::<EnvironmentMachineKind>())
            .transpose()
            .map_err(|_| "This icon is not known.".to_owned())?;
        let patch = ClientServerSettingsPatch {
            environment_icon: Some(icon),
            ..ClientServerSettingsPatch::default()
        };
        save_settings(server_id(&id).to_owned(), patch).await
    }

    /// How much of the new work it gets, 0 to 100.
    pub async fn set_weight(id: String, weight: u32) -> Result<(), String> {
        let weight = u8::try_from(weight.min(100)).unwrap_or(100);
        ask(|all| all.set_weight(id, weight)).await
    }

    /// Whether new threads are spread over the computers.
    pub async fn set_load_balancing(enabled: bool) -> Result<(), String> {
        ask(|all| all.set_load_balancing(enabled)).await
    }

    /// Tries again now.
    pub async fn retry(id: String) -> Result<(), String> {
        if let Some(client) = live::client() {
            let key = ServerKey::new(server_id(&id));
            if let Some(all) = all()
                && all
                    .snapshot()
                    .machines
                    .iter()
                    .any(|machine| machine.id == id && machine.retry_claude)
                && uses_claude(&client, &key)
                && client
                    .connection(&key)
                    .is_some_and(|status| status.phase == Phase::Connected)
            {
                return ensure_claude(all, key, true).await;
            }
            client.retry(key);
        }
        ask(|all| all.retry(id)).await
    }

    /// Gives the server there this app's version. One of an SSH connection is stopped with its
    /// agents, any other does it by itself once no agent works.
    pub async fn update(id: String) -> Result<(), String> {
        if let Some(client) = live::client() {
            let key = ServerKey::new(server_id(&id));
            let config = client.server(&key).and_then(|server| server.config.clone());
            if config.as_deref().is_some_and(connections::can_update) {
                return connections::update(&client, key).await;
            }
        }
        ask(|all| all.update(id)).await
    }

    /// Stops the server there, and the agents it runs.
    pub async fn stop(id: String) -> Result<(), String> {
        ask(|all| all.stop(id)).await
    }

    /// Stops the server there, and the agents it runs, before the app quits. The next start of the
    /// app starts it again.
    pub async fn end(id: String) -> Result<(), String> {
        ask(|all| all.end(id)).await
    }

    /// Takes it from the list, with `uninstall` also Vanish from the computer. Projects and
    /// chats stay there.
    pub async fn remove(id: String, uninstall: bool) -> Result<(), String> {
        ask(|all| all.remove(id, uninstall)).await
    }

    /// Hands the answer to ssh.
    pub fn answer(prompt: String, text: String) {
        if let (Some(all), Ok(prompt)) = (all(), prompt.parse()) {
            all.answer(prompt, text);
        }
    }

    /// Leaves the question unanswered, which gives up the connection.
    pub fn dismiss(prompt: String) {
        if let (Some(all), Ok(prompt)) = (all(), prompt.parse()) {
            all.dismiss(prompt);
        }
    }
}
