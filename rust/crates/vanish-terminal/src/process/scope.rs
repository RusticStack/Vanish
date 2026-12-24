//! Linux: each agent and terminal in its own systemd scope under one memory-limited slice, so a
//! runaway one is stopped before the server and sshd are. Mirrors `process/agentScope.ts`.
//! Without a systemd user manager, commands only get their OOM score raised.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use super::run::{RunInput, RunOutput, TimeoutBehavior, run};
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
const LAUNCH_SCRIPT: &str = "{ echo 300 >/proc/self/oom_score_adj; } 2>/dev/null\nexec \"$@\"";
const SCOPED_LAUNCH_SCRIPT: &str = "{ echo 300 >/proc/self/oom_score_adj; } 2>/dev/null\n: \"${XDG_RUNTIME_DIR:=$1}\"\nexport XDG_RUNTIME_DIR\nshift\nexec \"$@\"";
/// SD_MESSAGE_UNIT_OOMD_KILL, which the user manager logs for a unit systemd-oomd killed.
const OOMD_MESSAGE_ID: &str = "d989611b15e44c9dbf31e3c81256e4ed";
const MAX_TRACKED_THREADS: usize = 500;
const POLL_INTERVAL: Duration = Duration::from_millis(100);
const POLL_ATTEMPTS: u32 = 20;
const GIB: u64 = 1024 * 1024 * 1024;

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
    /// Serves several threads, so none of them can force-stop it or be charged its memory.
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
    oom_policy: bool,
}

#[derive(Debug)]
struct Tracked {
    thread_id: String,
    unit: String,
    shared: bool,
    oom_killed: bool,
    pid: Option<u32>,
    /// Kills counted while the agent was still alive, so a tool's.
    tool_oom_kills: u64,
    force_killed: bool,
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

#[derive(Debug)]
pub struct AgentScopes {
    shell: String,
    owned_slice: String,
    systemd: Option<Systemd>,
    /// Oldest first.
    tracked: Mutex<Vec<Tracked>>,
    applied_memory: tokio::sync::Mutex<Option<(u64, bool)>>,
}

impl AgentScopes {
    /// Probes systemd and stops agents a previous server left running. Call it before any
    /// recovery, so two copies of one session never work in the same worktree.
    pub async fn start(state_dir: &Path, has_other_live_owner: bool) -> Arc<Self> {
        let env: Env = std::env::vars().collect();
        let here = PathBuf::from("/");
        let find = |name: &str| {
            super::find_program(name, &env, &here).map(|p| p.to_string_lossy().into_owned())
        };
        let shell = if Path::new("/bin/sh").exists() {
            "/bin/sh".to_owned()
        } else {
            find("sh").unwrap_or_else(|| "/bin/sh".to_owned())
        };
        let mut scopes = Self {
            shell,
            owned_slice: owned_slice(state_dir),
            systemd: None,
            tracked: Mutex::new(Vec::new()),
            applied_memory: tokio::sync::Mutex::new(None),
        };
        let runtime_dir = env.get("XDG_RUNTIME_DIR").filter(|d| !d.is_empty());
        match (runtime_dir, find("systemd-run"), find("systemctl")) {
            (Some(runtime_dir), Some(run), Some(ctl)) => {
                if !has_other_live_owner {
                    scopes.stop_leftovers(&ctl).await;
                }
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
                    let systemd = Systemd {
                        run,
                        ctl: ctl.clone(),
                        runtime_dir: runtime_dir.clone(),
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
            _ => tracing::info!("agent scopes are off: no systemd user manager"),
        }
        Arc::new(scopes)
    }

    pub fn enabled(&self) -> bool {
        self.systemd.is_some()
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

    /// The command that runs `input` inside its own scope.
    pub async fn wrap(self: &Arc<Self>, input: WrapInput) -> Wrapped {
        let env: Env = input
            .env
            .clone()
            .unwrap_or_else(|| std::env::vars().collect());
        let cwd = std::env::current_dir().unwrap_or_else(|_| "/".into());
        let Some(resolved) = super::find_program(&input.command, &env, &cwd) else {
            return Wrapped {
                command: input.command,
                args: input.args,
                unit: None,
            };
        };
        let resolved = resolved.to_string_lossy().into_owned();
        let mut args = vec!["-c".to_owned()];
        let Some(systemd) = &self.systemd else {
            args.extend([LAUNCH_SCRIPT.into(), "vanish-agent".into(), resolved]);
            args.extend(input.args);
            return Wrapped {
                command: self.shell.clone(),
                args,
                unit: None,
            };
        };
        self.apply_memory_limits().await;
        let unit = unit_name(&input.name);
        // An agent outlives a tool's OOM kill. Terminals and browsers have no agent to spare.
        let continuing = systemd.oom_policy && (input.shared || input.thread_id.is_some());
        let owned = input.thread_id.is_some() && !(continuing && input.shared);
        if let Some(thread_id) = &input.thread_id {
            self.track(thread_id, owned.then(|| unit.clone()), input.shared)
                .await;
        }
        let slice = if input.survives_restart {
            AGENT_SLICE
        } else {
            &self.owned_slice
        };
        args.extend(
            [
                SCOPED_LAUNCH_SCRIPT,
                "vanish-agent",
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

    /// Records the agent's own PID, which tells its OOM kill from a tool's.
    pub fn hold(&self, unit: &str, pid: u32) {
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

    async fn track(self: &Arc<Self>, thread_id: &str, unit: Option<String>, shared: bool) {
        let previous = self.untrack(thread_id);
        if let Some(unit) = unit {
            self.tracked().push(Tracked {
                thread_id: thread_id.to_owned(),
                unit,
                shared,
                oom_killed: false,
                pid: None,
                tool_oom_kills: 0,
                force_killed: false,
                diagnosed: false,
            });
        }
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
            .any(|line| line.parse() == Ok(pid));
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
        for _ in 0..POLL_ATTEMPTS {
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
            .map(|t| (t.thread_id.clone(), t.force_killed));
        if let Some((thread_id, force_killed)) = owner
            && systemd.oom_policy
        {
            if sigkill && !force_killed {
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

    /// SIGKILLs everything in the thread's own scope, which works even while it is throttled.
    pub async fn kill(&self, thread_id: &str) -> bool {
        let Some(systemd) = &self.systemd else {
            return false;
        };
        let Some((unit, shared)) = self.entry(thread_id, |t| (t.unit.clone(), t.shared)) else {
            return false;
        };
        if shared {
            return false;
        }
        let args = [
            "--user",
            "show",
            &unit,
            "--property=ActiveState,ControlGroup",
        ];
        let Some(shown) = quick(&systemd.ctl, &args).await else {
            return false;
        };
        if shown.code != Some(0) || key_value(&shown.stdout, "ActiveState") != "active" {
            return false;
        }
        self.entry(thread_id, |t| t.force_killed = true);
        // cgroup.kill (Linux 5.14+) ends the whole tree at once; systemd's kill is the fallback.
        let group = key_value(&shown.stdout, "ControlGroup");
        if !group.is_empty()
            && std::fs::write(format!("/sys/fs/cgroup{group}/cgroup.kill"), "1").is_ok()
        {
            return true;
        }
        succeeds(&systemd.ctl, &["--user", "kill", "--signal=SIGKILL", &unit]).await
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
