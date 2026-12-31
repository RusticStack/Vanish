//! Linux: each agent and terminal in its own systemd scope under one memory-limited slice, so a
//! runaway one is stopped before the server and sshd are.
//!
//! Without a persistent user manager, a subreaper owns each standalone agent and its children.

use std::io;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
use rustix::process::{Pid, PidfdFlags, pidfd_open};
use tokio::io::Interest;
use tokio::io::unix::AsyncFd;

use super::run::{RunInput, RunOutput, TimeoutBehavior, run};
use super::{AgentLaunch, supervisor};
use crate::types::Env;

const AGENT_SLICE: &str = "app-vanish-agents.slice";
/// Owns every agent slice and competes with the server's unit under app.slice.
const PARENT_SLICE: &str = "app-vanish.slice";
const PARENT_PROPERTIES: [&str; 3] = ["CPUWeight=10", "IOWeight=10", "TasksMax=25%"];
/// The 90 s default would outlast the leftover wait; delegation lets rootless containers manage
/// their own cgroups.
const SCOPE_OPTIONS: [&str; 2] = ["--property=TimeoutStopSec=10s", "--property=Delegate=yes"];
/// Keeps an emptied OOMPolicy=continue scope loaded until its OOM count has been read.
const HOLD_SCRIPT: &str = "PATH=/usr/bin:/bin${PATH:+:$PATH} setsid sleep 2147483647 </dev/null >/dev/null 2>&1 &\nexec \"$@\"";
/// The scope launcher replaces itself, so this is also the agent's PID.
const AGENT_SCRIPT: &str = "printf %s \"$$\" >\"$1\" || exit 1\nshift\n";
/// The launcher stays in the original group so a forced group kill cannot take out the
/// subreaper before it has collected detached children. Preserve stdin for background sh.
const SUPERVISED: &str = "exec 3<&0\n\"$@\" <&3 3<&- &\nwait \"$!\"";
pub(super) const LAUNCH_SCRIPT: &str =
    "{ echo 300 >/proc/self/oom_score_adj; } 2>/dev/null\nexec \"$@\"";
const SCOPED_LAUNCH_SCRIPT: &str = "{ echo 300 >/proc/self/oom_score_adj; } 2>/dev/null\n: \"${XDG_RUNTIME_DIR:=$1}\"\nexport XDG_RUNTIME_DIR\nshift\nexec \"$@\"";
/// SD_MESSAGE_UNIT_OOMD_KILL, which the user manager logs for a unit systemd-oomd killed.
const OOMD_MESSAGE_ID: &str = "d989611b15e44c9dbf31e3c81256e4ed";
const MAX_TRACKED_THREADS: usize = 500;
const POLL_INTERVAL: Duration = Duration::from_millis(100);
const POLL_ATTEMPTS: u32 = 20;
/// How long the end of an agent may take to be explained. A busy computer needs seconds for it.
const DIAGNOSIS_LIMIT: Duration = Duration::from_secs(10);
const GIB: u64 = 1024 * 1024 * 1024;
/// How long a launch may take until the agent's PID is known and it is in its scope.
const LAUNCH_LIMIT: Duration = Duration::from_secs(30);
/// What an agent leaves behind has this long to end by itself.
pub(super) const LEFTOVER_LIMIT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Default)]
pub struct WrapInput {
    pub command: String,
    pub args: Vec<String>,
    /// What is launched, such as `terminal` or `claude`; part of the unit name.
    pub name: String,
    pub thread_id: Option<String>,
    pub env: Option<Env>,
    /// Terminals outlive a server restart; agents must stay eligible for cleanup.
    pub survives_restart: bool,
    /// Serves several threads, so none of them is charged its memory.
    pub shared: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Wrapped {
    pub command: String,
    pub args: Vec<String>,
    pub unit: Option<String>,
}

#[derive(Debug)]
struct Systemd {
    run: String,
    ctl: String,
    runtime_dir: String,
    /// The control group of [`AGENT_SLICE`].
    slice: String,
    oom_policy: bool,
}

#[derive(Debug)]
struct Tracked {
    thread_id: String,
    unit: String,
    oom_killed: bool,
    pid: Option<u32>,
    /// Kills counted while the agent was still alive, so a tool's.
    tool_oom_kills: u64,
    diagnosed: bool,
}

struct State {
    load: String,
    active: String,
    result: String,
    oom_policy: String,
    oom_kills: Option<u64>,
    populated: Option<bool>,
    control_group: String,
}

#[derive(Debug, PartialEq, Eq)]
enum Status {
    OomKilled,
    Gone,
    Running,
    Stopping,
}

/// Pipes can close before systemd records oom-kill; such scopes remain pending.
fn classify(state: &State) -> Status {
    if state.result == "oom-kill" {
        return Status::OomKilled;
    }
    if state.load != "loaded" || matches!(state.active.as_str(), "inactive" | "failed") {
        return Status::Gone;
    }
    // A continuing scope records no OOM result, so there is none to wait for.
    if state.oom_policy == "continue" {
        return if state.active == "deactivating" || state.populated == Some(false) {
            Status::Gone
        } else {
            Status::Running
        };
    }
    if state.active == "deactivating"
        || state.oom_kills.unwrap_or(0) > 0
        || state.populated == Some(false)
    {
        return Status::Stopping;
    }
    Status::Running
}

fn key_value<'a>(text: &'a str, key: &str) -> &'a str {
    text.lines()
        .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
        .map_or("", str::trim)
}

fn counter(text: &str, key: &str) -> Option<u64> {
    text.lines()
        .find_map(|line| line.strip_prefix(key)?.strip_prefix(' '))?
        .trim()
        .parse()
        .ok()
}

fn cgroup_file(control_group: &str, file: &str) -> String {
    if control_group.is_empty() {
        return String::new();
    }
    let path = format!("/sys/fs/cgroup{control_group}/{file}");
    std::fs::read_to_string(path).unwrap_or_default()
}

fn meminfo(key: &str) -> Option<u64> {
    let text = std::fs::read_to_string("/proc/meminfo").ok()?;
    let line = text.lines().find_map(|line| line.strip_prefix(key))?;
    let kib: u64 = line.trim_end_matches("kB").trim().parse().ok()?;
    Some(kib * 1024)
}

/// Agents leave about 6 GB free before throttling and 4 GB before an OOM kill (at least half and
/// three quarters of RAM). Without swap, MemoryHigh stalls every agent and never reaches the kill.
fn memory_limits(total: u64, has_swap: bool) -> [String; 2] {
    let high = if has_swap {
        total.saturating_sub(6 * GIB).max(total / 2).to_string()
    } else {
        "infinity".to_owned()
    };
    let max = total.saturating_sub(4 * GIB).max(total / 4 * 3);
    [format!("MemoryHigh={high}"), format!("MemoryMax={max}")]
}

async fn command(program: &str, args: &[&str], timeout: Duration) -> Option<RunOutput> {
    run(RunInput {
        command: program.to_owned(),
        args: args.iter().map(|&a| a.to_owned()).collect(),
        timeout,
        timeout_behavior: TimeoutBehavior::Error,
        ..RunInput::default()
    })
    .await
    .ok()
}

async fn quick(program: &str, args: &[&str]) -> Option<RunOutput> {
    command(program, args, Duration::from_secs(5)).await
}

async fn succeeds(program: &str, args: &[&str]) -> bool {
    quick(program, args)
        .await
        .is_some_and(|o| o.code == Some(0))
}

/// A stable name for this server's own slice.
fn owned_slice(state_dir: &Path) -> String {
    use sha2::{Digest, Sha256};
    let hash = Sha256::digest(state_dir.to_string_lossy().as_bytes());
    let hex: String = hash.iter().take(6).map(|b| format!("{b:02x}")).collect();
    format!("app-vanish-agents-{hex}.slice")
}

fn unit_name(name: &str) -> String {
    let mut random = [0; 4];
    let _ = getrandom::fill(&mut random);
    format!("vanish-{name}-{:08x}.scope", u32::from_le_bytes(random))
}

/// A user's manager ends with their last login session, and every scope in it. A server that
/// somebody started over SSH goes on, so its agents must not depend on such a manager.
fn manager_outlives(own_group: &str, lingers: bool) -> bool {
    let below = |part: &str| part.starts_with("user@") && part.ends_with(".service");
    lingers || own_group.trim().split('/').any(below)
}

fn user_lingers() -> bool {
    let user = rustix::process::getuid().as_raw().to_string();
    let accounts = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    let name = accounts.lines().find_map(|line| {
        let mut fields = line.split(':');
        let name = fields.next()?;
        (fields.nth(1) == Some(user.as_str())).then_some(name)
    });
    // Accounts from a directory service are not in the file.
    let name = name
        .map(str::to_owned)
        .or_else(|| std::env::var("USER").ok());
    name.is_some_and(|name| Path::new("/var/lib/systemd/linger").join(name).exists())
}

#[expect(
    unsafe_code,
    reason = "tokio has no safe way to wait for a file descriptor"
)]
fn watch(fd: OwnedFd) -> io::Result<AsyncFd<OwnedFd>> {
    // SAFETY: an `OwnedFd` is open and stays the same for as long as the `AsyncFd` holds it.
    Ok(unsafe { AsyncFd::register_with_interest(fd, Interest::READABLE) }?)
}

/// Waits without polling until a file of the system changes.
pub(super) struct Changes(AsyncFd<OwnedFd>);

impl Changes {
    pub(super) fn on(path: &Path, flags: WatchFlags) -> io::Result<Self> {
        let inotify = inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC)?;
        inotify::add_watch(&inotify, path, flags)?;
        watch(inotify).map(Self)
    }

    pub(super) async fn next(&self) {
        loop {
            let Ok(mut ready) = self.0.readable().await else {
                return std::future::pending().await;
            };
            let read = ready.try_io(|watch| Ok(rustix::io::read(watch, &mut [0; 1024])?));
            match read {
                Ok(Ok(_)) => return,
                Ok(Err(_)) => return std::future::pending().await,
                Err(_) => {}
            }
        }
    }
}

fn launch_pids(text: &str) -> Option<(u32, Pid, u32)> {
    let pid = |s: &str| s.parse::<u32>().ok().filter(|n| *n > 1);
    let values: Vec<_> = text.split_whitespace().collect();
    let (launcher, root, program) = match values.as_slice() {
        [one] => (*one, *one, *one),
        [launcher, root, program] => (*launcher, *root, *program),
        _ => return None,
    };
    Some((
        pid(launcher)?,
        Pid::from_raw(i32::try_from(pid(root)?).ok()?)?,
        pid(program)?,
    ))
}

async fn told(file: &Path) -> Option<(u32, Pid, u32)> {
    let look = async {
        loop {
            // It can be there and still empty.
            if let Ok(text) = std::fs::read_to_string(file)
                && let Some(pids) = launch_pids(&text)
            {
                return Some(pids);
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    };
    let pid = tokio::time::timeout(LAUNCH_LIMIT, look)
        .await
        .ok()
        .flatten();
    let _ = std::fs::remove_file(file);
    pid
}

/// Whether the system has already killed the process, or it ends by itself. One that ran out of
/// memory is still listed for a while after its kill was counted.
fn is_dying(pid: u32) -> bool {
    const KILL: u64 = 1 << 8;
    const PF_EXITING: u64 = 4;
    let read = |file: &str| std::fs::read_to_string(format!("/proc/{pid}/{file}"));
    let (Ok(status), Ok(stat)) = (read("status"), read("stat")) else {
        return true;
    };
    let is_killed = ["SigPnd:", "ShdPnd:"].iter().any(|key| {
        let signals = status.lines().find_map(|line| line.strip_prefix(key));
        signals
            .and_then(|signals| u64::from_str_radix(signals.trim(), 16).ok())
            .is_some_and(|signals| signals & KILL != 0)
    });
    // The name before it may hold spaces and parentheses.
    let flags = stat.rsplit_once(')').and_then(|(_, fields)| {
        let flags = fields.split_whitespace().nth(6)?;
        flags.parse::<u64>().ok()
    });
    is_killed || flags.is_some_and(|flags| flags & PF_EXITING != 0)
}

/// The control group of a process, once it is in its scope.
async fn scope_group(pid: Pid, unit: &str) -> Option<String> {
    let look = async {
        loop {
            let groups =
                std::fs::read_to_string(format!("/proc/{}/cgroup", pid.as_raw_nonzero())).ok()?;
            let group = groups.lines().find_map(|line| line.strip_prefix("0::"))?;
            if group.ends_with(unit) {
                return Some(group.to_owned());
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    };
    tokio::time::timeout(LAUNCH_LIMIT, look)
        .await
        .ok()
        .flatten()
}

/// Where the control groups of the agents are, below the root of all groups.
#[derive(Debug, Clone, Default)]
pub struct ControlGroups {
    pub slice: String,
    pub agents: Vec<ControlGroup>,
}

#[derive(Debug, Clone)]
pub struct ControlGroup {
    pub path: String,
    /// Not known for a program that several threads share.
    pub thread_id: Option<String>,
    /// What was launched, such as `claude`.
    pub agent: String,
}

#[derive(Debug)]
pub struct AgentScopes {
    shell: String,
    owned_slice: String,
    /// The PIDs of agents that just start.
    starting: PathBuf,
    supervised: PathBuf,
    launches: Mutex<Vec<(String, AgentLaunch)>>,
    systemd: Option<Systemd>,
    /// Oldest first.
    tracked: Mutex<Vec<Tracked>>,
    applied_memory: tokio::sync::Mutex<Option<(u64, bool)>>,
}

impl AgentScopes {
    /// Probes systemd and stops agents a previous server left running. Call it before any
    /// recovery, so two copies of one session never work in the same worktree.
    /// The caller holds the state directory, so everything it finds there is of a server that is
    /// gone.
    pub async fn start(state_dir: &Path) -> Arc<Self> {
        Self::start_in(state_dir, &std::env::vars().collect()).await
    }

    /// With the variables of `env` instead of this process's.
    pub async fn start_in(state_dir: &Path, env: &Env) -> Arc<Self> {
        let here = PathBuf::from("/");
        let find = |name: &str| {
            super::find_program(name, env, &here).map(|p| p.to_string_lossy().into_owned())
        };
        let shell = if Path::new("/bin/sh").exists() {
            "/bin/sh".to_owned()
        } else {
            find("sh").unwrap_or_else(|| "/bin/sh".to_owned())
        };
        let supervised = state_dir.join("supervised-agents");
        supervisor::stop_all(supervised.clone()).await;
        let starting = state_dir.join("starting-agents");
        let _ = std::fs::remove_dir_all(&starting);
        if let Err(error) = std::fs::create_dir_all(&starting) {
            tracing::warn!(%error, "agents cannot be watched");
        }
        let mut scopes = Self {
            shell,
            owned_slice: owned_slice(state_dir),
            starting,
            supervised,
            launches: Mutex::default(),
            systemd: None,
            tracked: Mutex::new(Vec::new()),
            applied_memory: tokio::sync::Mutex::new(None),
        };
        let own_group = std::fs::read_to_string("/proc/self/cgroup").unwrap_or_default();
        let outlives = manager_outlives(&own_group, user_lingers());
        let runtime_dir = env
            .get("XDG_RUNTIME_DIR")
            .filter(|d| outlives && !d.is_empty());
        match (runtime_dir, find("systemd-run"), find("systemctl")) {
            (Some(runtime_dir), Some(run), Some(ctl)) => {
                scopes.stop_leftovers(&ctl).await;
                let probe = async |extra: &[&str]| {
                    let slice = format!("--slice={AGENT_SLICE}");
                    let mut args = vec!["--user", "--scope", "--quiet", "--collect", &slice];
                    args.extend(SCOPE_OPTIONS);
                    args.extend(extra);
                    args.extend(["--", "true"]);
                    succeeds(&run, &args).await
                };
                // Scopes take OOMPolicy from systemd 253; older managers still get scopes.
                let oom_policy = probe(&["--property=OOMPolicy=stop"]).await;
                if oom_policy || probe(&[]).await {
                    let manager = quick(&ctl, &["--user", "show", "--property=ControlGroup"]).await;
                    let manager = manager
                        .filter(|shown| shown.code == Some(0))
                        .map(|shown| key_value(&shown.stdout, "ControlGroup").to_owned());
                    let Some(manager) = manager.filter(|path| path.starts_with('/')) else {
                        tracing::warn!(
                            "cannot locate the systemd user manager, supervising agents directly"
                        );
                        return Arc::new(scopes);
                    };
                    let systemd = Systemd {
                        run,
                        ctl: ctl.clone(),
                        runtime_dir: runtime_dir.clone(),
                        slice: manager.trim_end_matches('/').to_owned()
                            + "/app.slice/"
                            + PARENT_SLICE
                            + "/"
                            + AGENT_SLICE,
                        oom_policy,
                    };
                    scopes.systemd = Some(systemd);
                    scopes.apply_memory_limits().await;
                    set_properties(&ctl, PARENT_SLICE, &PARENT_PROPERTIES).await;
                    tracing::info!(slice = AGENT_SLICE, oom_policy, "agent scopes are on");
                } else {
                    tracing::info!("agent scopes are off: no systemd user manager");
                }
            }
            _ => tracing::info!(
                "agent scopes are off: no systemd user manager that outlives a login"
            ),
        }
        Arc::new(scopes)
    }

    pub fn enabled(&self) -> bool {
        self.systemd.is_some()
    }

    /// Only known launches, never a search of unrelated host processes.
    pub fn launches(&self) -> Vec<AgentLaunch> {
        self.launches
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|(_, launch)| launch.clone())
            .collect()
    }

    /// Ends what still runs of the agents, once their sessions are closed.
    pub async fn shutdown(&self) {
        if let Some(systemd) = &self.systemd {
            let owned = format!("/sys/fs/cgroup{}/{}", systemd.slice, self.owned_slice);
            // cgroup.kill needs Linux 5.14.
            if Path::new(&owned).exists() && std::fs::write(owned + "/cgroup.kill", "1").is_err() {
                quick(&systemd.ctl, &["--user", "stop", &self.owned_slice]).await;
            }
        }
        supervisor::stop_all(self.supervised.clone()).await;
    }

    /// Where a new agent will run, including this server's owned slice when it is still empty.
    pub fn agent_slice(&self) -> Option<String> {
        Some(format!(
            "{}/{}",
            self.systemd.as_ref()?.slice,
            self.owned_slice
        ))
    }

    /// Where the memory of the agents can be read. Reads one folder.
    pub fn control_groups(&self) -> Option<ControlGroups> {
        let slice = &self.systemd.as_ref()?.slice;
        let owned = format!("{slice}/{}", self.owned_slice);
        let units = std::fs::read_dir(format!("/sys/fs/cgroup{owned}"))
            .into_iter()
            .flatten();
        let tracked = self.tracked();
        let agents = units
            .filter_map(|entry| {
                let unit = entry.ok()?.file_name().into_string().ok()?;
                let name = unit.strip_prefix("vanish-")?.strip_suffix(".scope")?;
                Some(ControlGroup {
                    path: format!("{owned}/{unit}"),
                    thread_id: tracked
                        .iter()
                        .find(|t| t.unit == unit)
                        .map(|t| t.thread_id.clone()),
                    agent: name.rsplit_once('-')?.0.to_owned(),
                })
            })
            .collect();
        Some(ControlGroups {
            slice: slice.clone(),
            agents,
        })
    }

    async fn stop_leftovers(&self, ctl: &str) {
        let args = [
            "--user",
            "show",
            &self.owned_slice,
            "--property=ActiveState,ControlGroup",
        ];
        let Some(shown) = quick(ctl, &args).await else {
            return;
        };
        let events = cgroup_file(key_value(&shown.stdout, "ControlGroup"), "cgroup.events");
        if key_value(&shown.stdout, "ActiveState") != "active"
            || counter(&events, "populated") == Some(0)
        {
            return;
        }
        tracing::warn!(slice = %self.owned_slice, "stopping agents left by a previous server");
        let args = ["--user", "stop", &self.owned_slice];
        let stopped = command(ctl, &args, Duration::from_secs(30)).await;
        if stopped.is_none_or(|o| o.code != Some(0)) {
            tracing::warn!("could not stop agents left by a previous server");
        }
    }

    /// VMs and containers can resize RAM live, so each launch re-checks what the limits came from.
    async fn apply_memory_limits(&self) {
        let Some(systemd) = &self.systemd else {
            return;
        };
        let mut applied = self.applied_memory.lock().await;
        let Some(total) = meminfo("MemTotal:") else {
            return;
        };
        let has_swap = meminfo("SwapTotal:") != Some(0);
        if *applied == Some((total, has_swap)) {
            return;
        }
        let limits = memory_limits(total, has_swap);
        let limits = [limits[0].as_str(), limits[1].as_str()];
        if set_properties(&systemd.ctl, AGENT_SLICE, &limits).await {
            *applied = Some((total, has_swap));
        }
    }

    fn tracked(&self) -> std::sync::MutexGuard<'_, Vec<Tracked>> {
        self.tracked.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The command that runs `input` inside its own scope. An agent is then watched until it ends;
    /// what it leaves behind ends with it.
    pub async fn wrap(self: &Arc<Self>, input: WrapInput) -> Wrapped {
        let env: Env = input
            .env
            .clone()
            .unwrap_or_else(|| std::env::vars().collect());
        let cwd = std::env::current_dir().unwrap_or_else(|_| "/".into());
        let resolved = match super::find_program(&input.command, &env, &cwd) {
            Some(path) => path.to_string_lossy().into_owned(),
            // The Claude worker can unpack its Node runtime after placement. Keep an
            // agent supervised even when only the eventual launcher can resolve its path.
            None if !input.survives_restart && (input.shared || input.thread_id.is_some()) => {
                input.command.clone()
            }
            None => {
                return Wrapped {
                    command: input.command,
                    args: input.args,
                    unit: None,
                };
            }
        };
        let unit = unit_name(&input.name);
        let script = |rest: &str| {
            let first = if input.survives_restart {
                ""
            } else {
                AGENT_SCRIPT
            };
            [first, rest].concat()
        };
        let mut watched = Vec::new();
        if !input.survives_restart {
            let file = self.starting.join(&unit);
            let mut lease = None;
            if self.systemd.is_none() {
                let control = self.supervised.join(&unit);
                match supervisor::Lease::create(control.clone()) {
                    Ok(writer) => lease = Some(writer),
                    Err(error) => {
                        tracing::warn!(%error, "cannot supervise the agent");
                        return Wrapped {
                            command: self.shell.clone(),
                            args: vec!["-c".into(), "exit 1".into()],
                            unit: None,
                        };
                    }
                }
                let server = std::process::id();
                watched.extend([
                    format!("/proc/{server}/exe"),
                    supervisor::COMMAND.into(),
                    server.to_string(),
                    control.to_string_lossy().into_owned(),
                ]);
            }
            watched.push(file.to_string_lossy().into_owned());
            let scopes = Arc::clone(self);
            let following = unit.clone();
            let owner = input.thread_id.clone();
            let shared = input.shared;
            tokio::spawn(async move {
                scopes.follow(&following, file, owner, shared).await;
                scopes
                    .launches
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .retain(|(unit, _)| unit != &following);
                drop(lease);
            });
        }
        let mut args = vec!["-c".to_owned()];
        let Some(systemd) = &self.systemd else {
            let launch = if input.survives_restart {
                LAUNCH_SCRIPT
            } else {
                SUPERVISED
            };
            args.extend([launch.to_owned(), "vanish-agent".into()]);
            args.extend(watched);
            args.push(resolved);
            args.extend(input.args);
            return Wrapped {
                command: self.shell.clone(),
                args,
                unit: None,
            };
        };
        self.apply_memory_limits().await;
        // An agent outlives a tool's OOM kill. Terminals and browsers have no agent to spare.
        let continuing = systemd.oom_policy && (input.shared || input.thread_id.is_some());
        let owned = input.thread_id.is_some();
        if let Some(thread_id) = &input.thread_id {
            self.track(thread_id, unit.clone()).await;
        }
        let slice = if input.survives_restart {
            AGENT_SLICE
        } else {
            &self.owned_slice
        };
        args.extend([script(SCOPED_LAUNCH_SCRIPT), "vanish-agent".into()]);
        args.extend(watched);
        args.extend(
            [
                &systemd.runtime_dir,
                &systemd.run,
                "--user",
                "--scope",
                "--quiet",
                // systemd < 250 forks pkttyagent when stdin is a tty.
                "--no-ask-password",
                &format!("--slice={slice}"),
                &format!("--unit={unit}"),
            ]
            .map(str::to_owned),
        );
        args.extend(SCOPE_OPTIONS.map(str::to_owned));
        if systemd.oom_policy {
            let policy = if continuing { "continue" } else { "stop" };
            args.push(format!("--property=OOMPolicy={policy}"));
        }
        // Without an owning thread nothing reads the result, so a failed unit may unload.
        if !owned {
            args.push("--collect".into());
        }
        args.push("--".into());
        if owned && continuing {
            args.extend(
                [self.shell.as_str(), "-c", HOLD_SCRIPT, "vanish-agent"].map(str::to_owned),
            );
        }
        args.push(resolved);
        args.extend(input.args);
        Wrapped {
            command: self.shell.clone(),
            args,
            unit: Some(unit),
        }
    }

    /// Watches an agent until it ends, then ends what it left. An agent can be the child of
    /// another program, so its end is read from the system.
    async fn follow(
        self: &Arc<Self>,
        unit: &str,
        file: PathBuf,
        thread_id: Option<String>,
        shared: bool,
    ) {
        let Some((launcher, pid, program)) = told(&file).await else {
            return;
        };
        let number = pid.as_raw_nonzero().get().unsigned_abs();
        self.hold(unit, number);
        let started = super::table::started(number);
        let register = |control_group| {
            if (thread_id.is_some() || shared)
                && let Some(started) = started
            {
                let launch = AgentLaunch {
                    launcher,
                    root: number,
                    started,
                    program,
                    control_group,
                    thread_id,
                };
                self.launches
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push((unit.to_owned(), launch));
            }
        };
        let process = pidfd_open(pid, PidfdFlags::NONBLOCK).map_err(io::Error::from);
        let process = process.and_then(watch);
        let ended = async {
            match &process {
                Ok(process) => drop(process.readable().await),
                // It has already ended, or the system is older than Linux 5.3.
                Err(_) => {
                    while rustix::process::test_kill_process(pid).is_ok() {
                        tokio::time::sleep(Duration::from_secs(1)).await;
                    }
                }
            }
        };
        let mut ended = std::pin::pin!(ended);
        if self.systemd.is_none() {
            register(None);
            ended.await;
            return;
        }
        let group = tokio::select! {
            () = &mut ended => None,
            group = scope_group(pid, unit) => group,
        };
        let Some(group) = group else {
            self.stop(unit, false, None).await;
            return;
        };
        register(Some(group.clone()));
        let kills = || counter(&cgroup_file(&group, "memory.events"), "oom_kill").unwrap_or(0);
        let mut of_tools = kills();
        let changes = Changes::on(
            Path::new(&format!("/sys/fs/cgroup{group}/memory.events")),
            WatchFlags::MODIFY,
        )
        .ok();
        loop {
            let changed = async {
                match &changes {
                    Some(changes) => changes.next().await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                biased;
                () = &mut ended => break,
                () = changed => {}
            }
            // The agent's own end shows a moment after the kill was counted.
            tokio::select! {
                biased;
                () = &mut ended => break,
                () = tokio::time::sleep(POLL_INTERVAL) => {}
            }
            // On a busy computer that moment is longer.
            let counted = kills();
            if !is_dying(number) {
                of_tools = counted;
            }
        }
        let emptied = counter(&cgroup_file(&group, "cgroup.events"), "populated") != Some(1);
        if let Some(entry) = self.tracked().iter_mut().find(|t| t.unit == unit) {
            entry.tool_oom_kills = of_tools;
        }
        // An agent that just ends leaves its scope held. The tool servers it started then see the
        // end of their input and have time to end by themselves.
        let killed = kills() > of_tools || emptied;
        self.stop(unit, killed, (!killed).then_some(LEFTOVER_LIMIT))
            .await;
    }

    /// Records the agent's own PID, which tells its OOM kill from a tool's.
    fn hold(&self, unit: &str, pid: u32) {
        if let Some(tracked) = self.tracked().iter_mut().find(|t| t.unit == unit) {
            tracked.pid = Some(pid);
        }
    }

    async fn read_scope(&self, unit: &str) -> Option<State> {
        let ctl = &self.systemd.as_ref()?.ctl;
        let properties = "--property=LoadState,ActiveState,Result,OOMPolicy,ControlGroup";
        let shown = quick(ctl, &["--user", "show", unit, properties]).await?;
        if shown.code != Some(0) {
            return None;
        }
        let control_group = key_value(&shown.stdout, "ControlGroup").to_owned();
        let memory = cgroup_file(&control_group, "memory.events");
        let events = cgroup_file(&control_group, "cgroup.events");
        Some(State {
            load: key_value(&shown.stdout, "LoadState").to_owned(),
            active: key_value(&shown.stdout, "ActiveState").to_owned(),
            result: key_value(&shown.stdout, "Result").to_owned(),
            oom_policy: key_value(&shown.stdout, "OOMPolicy").to_owned(),
            oom_kills: counter(&memory, "oom_kill"),
            populated: counter(&events, "populated").map(|p| p == 1),
            control_group,
        })
    }

    /// Resets a unit that ends up failed, so it does not stay listed.
    fn forget(self: &Arc<Self>, unit: String) {
        let scopes = Arc::clone(self);
        tokio::spawn(async move {
            for _ in 0..120 {
                let Some(state) = scopes.read_scope(&unit).await else {
                    return;
                };
                if state.active == "failed" {
                    if let Some(systemd) = &scopes.systemd {
                        quick(&systemd.ctl, &["--user", "reset-failed", &unit]).await;
                    }
                    return;
                }
                if state.active != "deactivating" {
                    return;
                }
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        });
    }

    fn untrack(&self, thread_id: &str) -> Option<Tracked> {
        let mut tracked = self.tracked();
        let at = tracked.iter().position(|t| t.thread_id == thread_id)?;
        Some(tracked.remove(at))
    }

    async fn track(self: &Arc<Self>, thread_id: &str, unit: String) {
        let previous = self.untrack(thread_id);
        self.tracked().push(Tracked {
            thread_id: thread_id.to_owned(),
            unit,
            oom_killed: false,
            pid: None,
            tool_oom_kills: 0,
            diagnosed: false,
        });
        if let Some(previous) = previous {
            self.forget(previous.unit);
        }
        let oldest = {
            let tracked = self.tracked();
            (tracked.len() > MAX_TRACKED_THREADS)
                .then(|| tracked.first().map(|t| t.unit.clone()))
                .flatten()
        };
        if let Some(unit) = oldest {
            let status = self.read_scope(&unit).await.as_ref().map(classify);
            let mut tracked = self.tracked();
            if let Some(at) = tracked.iter().position(|t| t.unit == unit) {
                let entry = tracked.remove(at);
                if matches!(status, None | Some(Status::Running | Status::Stopping)) {
                    tracked.push(entry);
                } else {
                    drop(tracked);
                    self.forget(unit);
                }
            }
        }
    }

    /// Whether the continuing scope's agent still runs; `None` when that cannot be told.
    fn agent_alive(&self, unit: &str, state: &State) -> Option<bool> {
        let mut tracked = self.tracked();
        let entry = tracked.iter_mut().find(|t| t.unit == unit)?;
        let pid = entry.pid.filter(|_| state.oom_policy == "continue")?;
        let alive = cgroup_file(&state.control_group, "cgroup.procs")
            .lines()
            .any(|line| line.parse() == Ok(pid))
            && !is_dying(pid);
        if alive {
            entry.tool_oom_kills = state.oom_kills.unwrap_or(entry.tool_oom_kills);
        }
        Some(alive)
    }

    fn entry<T>(&self, thread_id: &str, read: impl FnOnce(&mut Tracked) -> T) -> Option<T> {
        self.tracked()
            .iter_mut()
            .find(|t| t.thread_id == thread_id)
            .map(read)
    }

    fn mark_oom_killed(&self, thread_id: &str) {
        self.entry(thread_id, |t| t.oom_killed = true);
        tracing::warn!(thread_id, "agent scope was killed: out of memory");
    }

    /// Whether the thread's agent died because it ran out of memory.
    pub async fn oom_killed(self: &Arc<Self>, thread_id: &str) -> bool {
        let Some((unit, killed)) = self.entry(thread_id, |t| (t.unit.clone(), t.oom_killed)) else {
            return false;
        };
        if killed {
            return true;
        }
        let Some(oom_policy) = self.systemd.as_ref().map(|s| s.oom_policy) else {
            return false;
        };
        let asked = Instant::now();
        while asked.elapsed() < DIAGNOSIS_LIMIT {
            let state = self.read_scope(&unit).await;
            let status = state.as_ref().map(classify);
            let alive = match (&state, &status) {
                (Some(state), Some(Status::Running)) => self.agent_alive(&unit, state),
                _ => None,
            };
            let Some((killed, diagnosed)) = self.entry(thread_id, |t| (t.oom_killed, t.diagnosed))
            else {
                return false;
            };
            // `stop` may have diagnosed the exit during the reads above.
            if killed {
                return true;
            }
            let Some(status) = status else {
                return false;
            };
            // The agent is gone but `stop` has yet to see its exit.
            let undiagnosed =
                oom_policy && !diagnosed && (alive == Some(false) || status == Status::Gone);
            if status == Status::Running && !undiagnosed {
                return false;
            }
            if undiagnosed || status == Status::Stopping {
                tokio::time::sleep(POLL_INTERVAL).await;
                continue;
            }
            self.forget(unit);
            if status == Status::Gone {
                return false;
            }
            self.mark_oom_killed(thread_id);
            return true;
        }
        false
    }

    async fn oomd_killed(&self, unit: &str) -> bool {
        let unit = format!("--user-unit={unit}");
        let id = format!("MESSAGE_ID={OOMD_MESSAGE_ID}");
        for _ in 0..POLL_ATTEMPTS {
            let args = ["--user", &unit, "--quiet", "--output=cat", "--lines=1", &id];
            match quick("journalctl", &args).await {
                Some(logged) if logged.code == Some(0) => {
                    if !logged.stdout.trim().is_empty() {
                        return true;
                    }
                }
                _ => return false,
            }
            tokio::time::sleep(POLL_INTERVAL).await;
        }
        false
    }

    /// False when systemctl failed, so the scope may still be loaded.
    async fn stop_exited(&self, unit: &str, sigkill: bool, delay: Option<Duration>) -> bool {
        let Some(systemd) = &self.systemd else {
            return true;
        };
        let Some(state) = self.read_scope(unit).await else {
            return false;
        };
        let owner = self
            .tracked()
            .iter()
            .find(|t| t.unit == unit && !t.diagnosed)
            .map(|t| t.thread_id.clone());
        if let Some(thread_id) = owner
            && systemd.oom_policy
        {
            if sigkill {
                // memory.events names no victim: a kill counted since the agent was last seen
                // alive is taken for the agent's own.
                let alive = self.agent_alive(unit, &state);
                let tools = self.entry(&thread_id, |t| t.tool_oom_kills).unwrap_or(0);
                let kernel = alive == Some(false) && state.oom_kills.unwrap_or(0) > tools;
                if kernel || self.oomd_killed(unit).await {
                    self.mark_oom_killed(&thread_id);
                }
            }
            self.entry(&thread_id, |t| t.diagnosed = true);
        }
        if state.load != "loaded"
            || state.active != "active"
            || state.result == "oom-kill"
            || state.populated == Some(false)
        {
            return true;
        }
        // Let OOMPolicy record its result before a manual stop can overwrite it.
        if systemd.oom_policy
            && state.oom_policy != "continue"
            && state.oom_kills.is_none_or(|kills| kills > 0)
        {
            return true;
        }
        if let Some(delay) = delay {
            tokio::time::sleep(delay).await;
        }
        let stopped = quick(&systemd.ctl, &["--user", "stop", "--no-block", unit]).await;
        // systemctl exits 5 for a unit that has unloaded since the read above.
        stopped.is_some_and(|o| matches!(o.code, Some(0 | 5)))
    }

    /// Reaps what is left after the owning agent exits, including `setsid` descendants.
    pub async fn stop(self: &Arc<Self>, unit: &str, sigkill: bool, delay: Option<Duration>) {
        if !unit.starts_with("vanish-") || !unit.ends_with(".scope") || self.systemd.is_none() {
            return;
        }
        if self.stop_exited(unit, sigkill, delay).await {
            return;
        }
        tracing::warn!(unit, "could not stop an exited agent's scope; retrying");
        let scopes = Arc::clone(self);
        let unit = unit.to_owned();
        tokio::spawn(async move {
            for _ in 0..5 {
                tokio::time::sleep(Duration::from_secs(5)).await;
                if scopes.stop_exited(&unit, sigkill, delay).await {
                    return;
                }
            }
            tracing::warn!(unit, "gave up stopping an exited agent's scope");
        });
    }

    /// Forgets the thread's scope before a new session is opened for it.
    pub fn clear(self: &Arc<Self>, thread_id: &str) {
        if let Some(previous) = self.untrack(thread_id) {
            self.forget(previous.unit);
        }
    }
}

async fn set_properties(ctl: &str, slice: &str, properties: &[&str]) -> bool {
    let mut args = vec!["--user", "set-property", "--runtime", slice];
    args.extend(properties);
    let ok = succeeds(ctl, &args).await;
    if !ok {
        tracing::warn!(slice, "could not set resource limits on an agents slice");
    }
    ok
}
