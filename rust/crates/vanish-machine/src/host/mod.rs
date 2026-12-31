//! The load of this computer: processors, memory and disks.

mod admission;
mod alerts;
mod cpu;
#[cfg(any(unix, test))]
mod headroom;
#[cfg(unix)]
mod linux;
mod mounts;
mod pressure;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::time::{Instant, MissedTickBehavior};
use vanish_contracts::{
    HostDiskSnapshot, HostPressure, HostPressureAgent, HostPressureLevel as Level,
    HostResourcesSnapshot, ThreadId,
};

use crate::disk::{Destination, DiskSpace, SlowPaths, destination, disk_space};
use crate::live::{Live, Watch};
use crate::time::now_ms;
use mounts::Mount;
#[cfg(windows)]
use pressure::Sample;
use pressure::{Availability, Tracker};

const SNAPSHOT_FRESH_FOR: Duration = Duration::from_secs(5);
const PRESSURE_INTERVAL: Duration = Duration::from_secs(5);
const PAIR_GAP: Duration = Duration::from_millis(200);
const DISK_LIMIT: Duration = Duration::from_secs(1);
const FOLDER_LIMIT: Duration = Duration::from_millis(500);
/// For all drives but those of Vanish together.
const OTHER_DISKS_LIMIT: Duration = Duration::from_secs(2);
const DRIVES_FRESH_FOR: Duration = Duration::from_secs(if cfg!(windows) { 300 } else { 0 });
const MAX_DISKS: usize = 16;

/// The control groups that hold the agents on Linux.
#[derive(Debug, Clone, Default)]
pub struct AgentGroups {
    /// The group above all of them, such as `/user.slice/…/app-agents.slice`.
    pub slice: String,
    pub agents: Vec<AgentGroup>,
}

#[derive(Debug, Clone)]
pub struct AgentGroup {
    pub control_group: String,
    pub thread_id: Option<String>,
    pub agent: String,
}

/// The load of this computer. Clones share their readings. Nothing is read unless somebody
/// watches or asks.
#[derive(Clone)]
pub struct HostResources {
    shared: Arc<Shared>,
}

struct Shared {
    folders: Vec<PathBuf>,
    agent_slice: Option<String>,
    agent_groups: Box<dyn Fn() -> Option<AgentGroups> + Send + Sync>,
    space: SlowPaths<DiskSpace>,
    destinations: SlowPaths<Destination>,
    canonical: SlowPaths<PathBuf>,
    drives: SlowPaths<Vec<Mount>>,
    #[cfg(windows)]
    queue: SlowPaths<u64>,
    capacity: tokio::sync::Mutex<Capacity>,
    snapshot: tokio::sync::Mutex<Snapshots>,
    pressure: tokio::sync::Mutex<PressureState>,
    sampled: tokio::sync::watch::Sender<()>,
    admission: admission::Admission,
    disk_level: Mutex<Level>,
    live: Arc<Live<HostPressure>>,
    alerts: Arc<Live<HostPressure>>,
}

#[derive(Default)]
struct Capacity {
    last: Option<(Instant, HostResourcesSnapshot)>,
    cpu: Option<cpu::Reading>,
}

#[derive(Default)]
struct Snapshots {
    last: Option<(Instant, HostResourcesSnapshot)>,
    drives: Option<(Instant, Vec<Mount>)>,
}

#[derive(Default)]
struct PressureState {
    last: Option<Observation>,
    tracker: Tracker,
    cpu: Option<cpu::Reading>,
    agent_cpu: Option<(Instant, HashMap<String, u64>)>,
}

#[derive(Clone)]
struct Observation {
    refresh: Instant,
    protected: bool,
    availability: Availability,
    report: HostPressure,
}

impl HostResources {
    /// `folders` are where Vanish stores its data and its worktrees. `agent_groups` tells where the
    /// agents run on Linux; elsewhere it returns `None`.
    pub fn new(
        folders: impl IntoIterator<Item = PathBuf>,
        agent_groups: impl Fn() -> Option<AgentGroups> + Send + Sync + 'static,
    ) -> Self {
        Self::for_agents(folders, None, agent_groups)
    }

    /// Placement needs only the target slice, even before there are any agent scopes to list.
    pub fn for_agents(
        folders: impl IntoIterator<Item = PathBuf>,
        agent_slice: Option<String>,
        agent_groups: impl Fn() -> Option<AgentGroups> + Send + Sync + 'static,
    ) -> Self {
        let mut unique: Vec<PathBuf> = Vec::new();
        for folder in folders {
            if !unique.contains(&folder) {
                unique.push(folder);
            }
        }
        Self {
            shared: Arc::new(Shared {
                folders: unique,
                agent_slice,
                agent_groups: Box::new(agent_groups),
                space: SlowPaths::default(),
                destinations: SlowPaths::default(),
                canonical: SlowPaths::default(),
                drives: SlowPaths::default(),
                #[cfg(windows)]
                queue: SlowPaths::default(),
                capacity: tokio::sync::Mutex::default(),
                snapshot: tokio::sync::Mutex::default(),
                pressure: tokio::sync::Mutex::default(),
                sampled: tokio::sync::watch::Sender::new(()),
                admission: admission::Admission::default(),
                disk_level: Mutex::new(Level::None),
                live: Live::new(),
                alerts: Live::new(),
            }),
        }
    }

    /// `server.getHostResources`; at most `SNAPSHOT_FRESH_FOR` old.
    pub async fn read(&self) -> HostResourcesSnapshot {
        let mut state = self.shared.snapshot.lock().await;
        if let Some((at, snapshot)) = &state.last
            && at.elapsed() < SNAPSHOT_FRESH_FOR
        {
            return snapshot.clone();
        }
        let (at, mut snapshot) = self.measured_capacity().await;
        let (space, disks) = self.disks(&mut state).await;
        snapshot.disk_free_bytes = Some(space.map(|space| space.free_bytes));
        snapshot.disk_total_bytes = Some(space.map(|space| space.total_bytes));
        snapshot.disks = (!disks.is_empty()).then_some(disks);
        state.last = Some((at, snapshot.clone()));
        snapshot
    }

    /// Placement shares the gauge's CPU and memory sample, even if a drive is stuck.
    pub async fn capacity(&self) -> HostResourcesSnapshot {
        self.measured_capacity().await.1
    }

    async fn measured_capacity(&self) -> (Instant, HostResourcesSnapshot) {
        let mut state = self.shared.capacity.lock().await;
        if let Some((at, snapshot)) = &state.last
            && at.elapsed() < SNAPSHOT_FRESH_FOR
        {
            return (*at, snapshot.clone());
        }
        // Since the last snapshot, because a short look would miss bursts.
        let (now, before) = read_cpu_since(state.cpu.take()).await;
        let slice = self.shared.agent_slice.clone();
        let memory = tokio::task::spawn_blocking(move || read_memory(slice.as_deref())).await;
        let (total, available) = memory.ok().flatten().unwrap_or((0, 0));
        let snapshot = HostResourcesSnapshot {
            sampled_at: now_ms(),
            cpu_utilization: before
                .zip(now.as_ref())
                .and_then(|(a, b)| cpu::utilization(&a, b)),
            cpu_count: now.as_ref().map_or(1, cpu::Reading::usable_count),
            available_memory_bytes: available.min(total),
            total_memory_bytes: total,
            disk_free_bytes: None,
            disk_total_bytes: None,
            disks: None,
        };
        state.cpu = now;
        let at = Instant::now();
        state.last = Some((at, snapshot.clone()));
        (at, snapshot)
    }

    /// Reads for as long as the watch lives and returns only changes (the `hostPressure` part of the
    /// server config).
    #[must_use]
    pub fn watch_pressure(&self) -> Watch<HostPressure> {
        let this = self.clone();
        self.shared.live.watch(|publish| async move {
            let mut interval = tokio::time::interval(PRESSURE_INTERVAL);
            interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
            loop {
                interval.tick().await;
                let pressure = this.sample_pressure().await.report;
                publish.send_if_modified(|last| {
                    let is_new = last.as_deref() != Some(&pressure);
                    if is_new {
                        *last = Some(Arc::new(pressure));
                    }
                    is_new
                });
            }
        })
    }

    /// The pressure now, for an agent that asks.
    pub async fn pressure(&self) -> HostPressure {
        match self.shared.live.latest() {
            Some(latest) => HostPressure::clone(&latest),
            None => self.sample_pressure().await.report,
        }
    }

    fn disk_level(&self) -> Level {
        *self
            .shared
            .disk_level
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// The actual destination volume may be different from every drive in the gauge.
    /// For a worktree yet to be made, use the nearest existing parent.
    pub async fn free_at(&self, path: &Path) -> Option<u64> {
        Some(
            self.shared
                .destinations
                .ask(path, DISK_LIMIT, destination)
                .await?
                .free,
        )
    }

    /// The volume of this destination and the bytes still available to this user.
    pub async fn volume_at(&self, path: &Path) -> Option<(u64, u64)> {
        let disk = self
            .shared
            .destinations
            .ask(path, DISK_LIMIT, destination)
            .await?;
        Some((disk.volume?, disk.free))
    }

    async fn space(&self, path: &Path) -> Option<DiskSpace> {
        self.shared
            .space
            .ask(path, DISK_LIMIT, |path| {
                disk_space(path).ok().filter(|space| space.total_bytes > 0)
            })
            .await
    }

    /// The space of the folders of Vanish, asked at the same time.
    async fn own_spaces(&self) -> Vec<(PathBuf, Option<DiskSpace>)> {
        let mut asked = tokio::task::JoinSet::new();
        for folder in self.shared.folders.clone() {
            let this = self.clone();
            asked.spawn(async move {
                let space = this.space(&folder).await;
                (folder, space)
            });
        }
        asked.join_all().await
    }

    async fn disks(&self, state: &mut Snapshots) -> (Option<DiskSpace>, Vec<HostDiskSnapshot>) {
        let own = self.own_spaces().await;
        let space = pressure::shortest(self.disk_level(), own.iter().map(|(_, space)| *space));
        let deadline = Instant::now() + OTHER_DISKS_LIMIT;
        let mounts = tokio::time::timeout_at(deadline, self.mounts(state))
            .await
            .unwrap_or_default();
        let mut disks = Vec::new();
        for mount in mounts {
            let path = PathBuf::from(&mount.path);
            let known = own.iter().find(|(folder, _)| *folder == path);
            let space = match known {
                Some((_, space)) => *space,
                None => tokio::time::timeout_at(deadline, self.space(&path))
                    .await
                    .ok()
                    .flatten(),
            };
            disks.extend(space.map(|space| HostDiskSnapshot {
                mount: mount.path,
                label: mount.label,
                free_bytes: space.free_bytes,
                total_bytes: space.total_bytes,
                is_vanish_storage: mount.is_ours.then_some(true),
                is_wsl_drive: mount.is_wsl_drive.then_some(true),
            }));
        }
        disks.sort_by(|a, b| {
            let key = |disk: &HostDiskSnapshot| (disk.is_vanish_storage, disk.total_bytes);
            key(b).cmp(&key(a)).then_with(|| a.mount.cmp(&b.mount))
        });
        (space, disks)
    }

    /// The volumes, ours first.
    async fn mounts(&self, state: &mut Snapshots) -> Vec<Mount> {
        if let Some((at, drives)) = &state.drives
            && at.elapsed() < DRIVES_FRESH_FOR
        {
            return drives.clone();
        }
        let mut folders = Vec::new();
        for folder in &self.shared.folders {
            let real = self
                .shared
                .canonical
                .ask(folder, FOLDER_LIMIT, |path| path.canonicalize().ok())
                .await;
            let real = real.unwrap_or_else(|| folder.clone());
            folders.push(real.to_string_lossy().into_owned());
        }
        let ask = move |_: &Path| Some(mounts::list(&folders));
        let all = Path::new("the list of drives");
        let mut drives = self
            .shared
            .drives
            .ask(all, OTHER_DISKS_LIMIT, ask)
            .await
            .unwrap_or_default();
        drives.sort_by_key(|mount| !mount.is_ours);
        drives.truncate(MAX_DISKS);
        if !drives.is_empty() {
            state.drives = Some((Instant::now(), drives.clone()));
        }
        drives
    }

    async fn sample_pressure(&self) -> Observation {
        let mut state = self.shared.pressure.lock().await;
        let state = &mut *state;
        let protected = self.shared.admission.enabled();
        if let Some(last) = &state.last {
            if last.protected != protected {
                state.tracker = Tracker::default();
                state.cpu = None;
            } else if Instant::now() < last.refresh {
                return last.clone();
            }
        }
        let began = Instant::now();
        let source = Arc::clone(&self.shared);
        let (agents, mut sample) = tokio::task::spawn_blocking(move || {
            let agents = (source.agent_groups)();
            let stalls = read_stalls(agents.as_ref(), protected);
            (agents, stalls)
        })
        .await
        .unwrap_or_default();
        sample.protected = protected;
        // Protection also needs the idle share on systems without stall counters.
        let previous = state.tracker.levels.cpu;
        let stalled = sample
            .cpu_some
            .map(|some| pressure::cpu_stall_level(previous, some));
        if protected
            || stalled.is_some_and(|level| level != Level::None)
            || sample.load_per_cpu.is_some()
        {
            let (now, before) = read_cpu_since(state.cpu.take()).await;
            sample.cpu_idle = before
                .zip(now.as_ref())
                .and_then(|(a, b)| cpu::idle_share(&a, b));
            state.cpu = now;
        }
        #[cfg(windows)]
        let spaces = {
            let queue = async {
                if !protected {
                    return None;
                }
                self.shared
                    .queue
                    .ask(Path::new("physical disk queue"), DISK_LIMIT, |_| {
                        crate::sys::disk_queue()
                    })
                    .await
            };
            let (spaces, queue) = tokio::join!(self.own_spaces(), queue);
            sample.disk_queue = queue;
            spaces
        };
        #[cfg(unix)]
        let spaces = self.own_spaces().await;
        sample.disk = pressure::shortest(self.disk_level(), spaces.into_iter().map(|(_, s)| s));
        let levels = state.tracker.grade(&sample, now_ms());
        *self
            .shared
            .disk_level
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = levels.disk;
        let is_short = levels.memory != Level::None || levels.cpu != Level::None;
        let agents = match agents {
            Some(agents) => {
                let before = state.agent_cpu.take();
                let read = move || read_agents(&agents, before, is_short);
                let (agent_cpu, usage) = tokio::task::spawn_blocking(read)
                    .await
                    .unwrap_or((None, Vec::new()));
                state.agent_cpu = agent_cpu;
                usage
            }
            None => Vec::new(),
        };
        let availability = state.tracker.availability;
        let refresh = if availability == Availability::Confirm {
            Instant::now() + Duration::from_millis(pressure::CONFIRM_MS)
        } else {
            began + PRESSURE_INTERVAL
        };
        let observed = Observation {
            refresh,
            protected,
            availability,
            report: state.tracker.report(sample.disk, agents),
        };
        state.last = Some(observed.clone());
        let _ = self.shared.sampled.send(());
        observed
    }
}

/// A reading and one from before to compare it with, taken now where there is no recent one.
async fn read_cpu_since(
    before: Option<cpu::Reading>,
) -> (Option<cpu::Reading>, Option<cpu::Reading>) {
    let read = || async { tokio::task::spawn_blocking(cpu::read).await.ok().flatten() };
    let now = read().await;
    let is_usable = before
        .as_ref()
        .zip(now.as_ref())
        .and_then(|(a, b)| cpu::idle_share(a, b));
    if is_usable.is_some() {
        return (now, before);
    }
    tokio::time::sleep(PAIR_GAP).await;
    (read().await, now)
}

type AgentCpu = Option<(Instant, HashMap<String, u64>)>;

#[cfg(windows)]
fn read_memory(_slice: Option<&str>) -> Option<(u64, u64)> {
    crate::sys::memory().ok()
}

#[cfg(unix)]
use linux::memory as read_memory;

#[cfg(windows)]
fn read_stalls(_agents: Option<&AgentGroups>, _protected: bool) -> Sample {
    let memory_available_share = crate::sys::memory()
        .ok()
        .filter(|(total, free)| *total > 0 && free <= total)
        .map(|(total, free)| free as f64 / total as f64);
    Sample {
        memory_available_share,
        ..Sample::default()
    }
}

#[cfg(unix)]
use linux::stalls as read_stalls;

#[cfg(windows)]
fn group_cpu(_group: &str) -> Option<u64> {
    None
}

#[cfg(windows)]
fn group_memory(_group: &str) -> u64 {
    0
}

#[cfg(unix)]
use linux::{group_cpu, group_memory};

/// The processor time of every agent now, and while something is short what each one uses.
fn read_agents(
    groups: &AgentGroups,
    before: AgentCpu,
    is_short: bool,
) -> (AgentCpu, Vec<HostPressureAgent>) {
    let now = Instant::now();
    let used: HashMap<String, u64> = groups
        .agents
        .iter()
        .filter_map(|agent| {
            Some((
                agent.control_group.clone(),
                group_cpu(&agent.control_group)?,
            ))
        })
        .collect();
    let before = before.filter(|(at, _)| now.duration_since(*at) <= Duration::from_secs(30));
    let cores = |group: &str| {
        let (at, before) = before.as_ref()?;
        let micros = now.duration_since(*at).as_micros();
        let added = used.get(group)?.saturating_sub(*before.get(group)?);
        (micros > 0).then_some(added as f64 / micros as f64)
    };
    let usage = |agent: &AgentGroup| HostPressureAgent {
        thread_id: agent
            .thread_id
            .clone()
            .and_then(|id| ThreadId::new(id).ok()),
        agent: agent.agent.clone(),
        memory_bytes: group_memory(&agent.control_group),
        cpu_cores: cores(&agent.control_group),
    };
    let agents = if is_short {
        groups.agents.iter().map(usage).collect()
    } else {
        Vec::new()
    };
    (Some((now, used)), agents)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn placement_can_read_while_the_gauge_is_waiting_on_a_drive() {
        let host = HostResources::new([], || panic!("placement must not enumerate agents"));
        let drives = host.shared.snapshot.lock().await;
        let first = tokio::time::timeout(Duration::from_secs(10), host.capacity())
            .await
            .unwrap();
        assert_eq!(first.disks, None);
        assert_eq!(first.disk_free_bytes, None);
        assert_eq!(first, host.capacity().await);
        assert!(drives.last.is_none());
        drop(drives);
        assert_eq!(host.read().await.sampled_at, first.sampled_at);
    }

    #[tokio::test]
    async fn finds_the_volume_before_the_new_worktree_exists() {
        let not_yet = Path::new(env!("CARGO_MANIFEST_DIR")).join("new project/worktrees/move");
        let host = HostResources::new([], || None);
        assert!(host.free_at(&not_yet).await.is_some());
        let (volume, free) = host.volume_at(&not_yet).await.unwrap();
        assert!(free > 0);
        let (parent, _) = host
            .volume_at(Path::new(env!("CARGO_MANIFEST_DIR")))
            .await
            .unwrap();
        assert_eq!(volume, parent);
    }

    #[tokio::test]
    async fn this_computer_can_be_read() {
        // Not the temporary folder, which can be a disk in memory. Those are not listed.
        let folder = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let host = HostResources::new([folder.clone(), folder], || None);
        let mut snapshot = host.read().await;
        for _ in 0..10 {
            if snapshot.disks.is_some() {
                break;
            }
            // Drives that answer too late are missing until the next reading.
            host.shared.snapshot.lock().await.last = None;
            snapshot = host.read().await;
        }
        assert!(
            snapshot
                .cpu_utilization
                .is_some_and(|used| (0.0..=1.0).contains(&used))
        );
        assert!(snapshot.cpu_count >= 1);
        assert!(snapshot.available_memory_bytes > 0);
        assert!(snapshot.available_memory_bytes < snapshot.total_memory_bytes);
        assert!(snapshot.disk_total_bytes.flatten() > snapshot.disk_free_bytes.flatten());
        let ours: Vec<_> = snapshot
            .disks
            .iter()
            .flatten()
            .filter(|disk| disk.is_vanish_storage == Some(true))
            .collect();
        assert_eq!(ours.len(), 1, "{:?}", snapshot.disks);
        assert_eq!(host.read().await.sampled_at, snapshot.sampled_at);

        let mut watch = host.watch_pressure();
        let watched = watch.next().await.unwrap();
        assert_eq!(*watched, host.pressure().await);
    }
}
