//! How loaded the computers are: the rows of the card beside a chat, and the warning while one of
//! them is short of memory, disk or processors.

use std::sync::Arc;

use crate::contracts::{
    HostDiskSnapshot, HostPressure, HostPressureAgent, HostPressureLevel as Level,
    HostResourcesSnapshot,
};
use crate::{ChatKey, Phase, ServerKey, ServerSnapshot};

const HOUR: i64 = 60 * 60 * 1000;

/// "840 B", "1.25 GB", "64.0 GB", "512 GB".
#[allow(clippy::cast_precision_loss)]
pub(crate) fn bytes(count: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if count < 1024 {
        return format!("{count} B");
    }
    let mut size = count as f64 / 1024.0;
    let mut unit = 0;
    loop {
        // Rounded before it is compared, so that 1023.6 KB reads "1.00 MB".
        let shown = [(2, 10.0), (1, 100.0)]
            .into_iter()
            .map(|(digits, below)| (format!("{size:.digits$}"), below))
            .find(|(shown, below)| shown.parse::<f64>().is_ok_and(|size| size < *below))
            .map_or_else(|| format!("{size:.0}"), |(shown, _)| shown);
        if unit == UNITS.len() - 1 || shown.parse::<f64>().is_ok_and(|size| size < 1024.0) {
            return format!("{shown} {}", UNITS[unit]);
        }
        size /= 1024.0;
        unit += 1;
    }
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]
fn percent(part: u64, whole: u64) -> u32 {
    if whole == 0 {
        return 0;
    }
    (part as f64 / whole as f64 * 100.0)
        .clamp(0.0, 100.0)
        .round() as u32
}

/// How badly work is held up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Warning,
    Error,
}

const fn tone(level: Level) -> Option<Tone> {
    match level {
        Level::None => None,
        Level::Elevated => Some(Tone::Warning),
        Level::Severe => Some(Tone::Error),
    }
}

/// One row: processors, memory or disk of a computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gauge {
    pub label: &'static str,
    /// Percent in use; none where it is not measured.
    pub used: Option<u32>,
    pub tone: Option<Tone>,
    pub value: String,
    /// What it means, in lines.
    pub hint: Vec<String>,
}

struct Space {
    free: u64,
    total: u64,
}

impl Space {
    fn new(free: u64, total: u64) -> Self {
        Self {
            free: free.min(total),
            total,
        }
    }

    const fn used(&self) -> u64 {
        self.total - self.free
    }

    fn percent(&self) -> u32 {
        percent(self.used(), self.total)
    }

    fn in_use(&self) -> String {
        format!("{} / {}", bytes(self.used()), bytes(self.total))
    }
}

fn disk_name(disk: &HostDiskSnapshot) -> String {
    let drive = match disk.mount.trim_end_matches('\\').as_bytes() {
        [letter, b':'] if letter.is_ascii_alphabetic() => {
            Some(format!("{}:", char::from(letter.to_ascii_uppercase())))
        }
        _ => None,
    };
    match (&disk.label, drive) {
        (Some(label), Some(drive)) => format!("{label} ({drive})"),
        (Some(label), None) => label.clone(),
        (None, Some(drive)) => drive,
        (None, None) => disk.mount.clone(),
    }
}

fn disk(sample: &HostResourcesSnapshot, pressure: Option<&HostPressure>) -> Option<Gauge> {
    let disks: Vec<(&HostDiskSnapshot, Space)> = sample
        .disks
        .iter()
        .flatten()
        .filter(|disk| disk.total_bytes > 0)
        .map(|disk| (disk, Space::new(disk.free_bytes, disk.total_bytes)))
        .collect();
    // A drive of Windows can hold the disk of WSL, so the two are not added up.
    let foreign = disks
        .iter()
        .filter(|(disk, _)| disk.is_wsl_drive == Some(true))
        .count();
    let all = (foreign == 0 || foreign == disks.len()).then(|| {
        disks.iter().fold(Space::new(0, 0), |sum, (_, disk)| {
            Space::new(sum.free + disk.free, sum.total + disk.total)
        })
    });
    let own = sample
        .disk_total_bytes
        .flatten()
        .filter(|total| *total > 0)
        .and_then(|total| Some(Space::new(sample.disk_free_bytes.flatten()?, total)));
    // Where Vanish keeps its data, else everything there is.
    let here = own.is_some();
    let shown = match (own, &all) {
        (Some(own), _) => own,
        (None, _) if disks.is_empty() => return None,
        (None, Some(all)) => Space::new(all.free, all.total),
        (None, None) => Space::new(disks[0].1.free, disks[0].1.total),
    };

    let level = pressure.map_or(Level::None, |pressure| pressure.disk);
    let told = pressure.and_then(|pressure| pressure.disk_free_bytes);
    let left = if here {
        Some(told.map_or(shown.free, |told| told.min(shown.free)))
    } else {
        told
    };
    let left = left.map_or_else(String::new, |left| format!(" · {} free", bytes(left)));
    let mut hint = match level {
        Level::None => Vec::new(),
        Level::Elevated => vec![format!("Running low on disk space{left}")],
        Level::Severe => vec![
            format!("Almost out of disk space{left}"),
            "Agents fail once the disk is full. Free space or remove unused worktrees.".into(),
        ],
    };
    let only = match disks.as_slice() {
        [(disk, space)] if !here || (space.total == shown.total && space.free == shown.free) => {
            Some(disk_name(disk))
        }
        _ => None,
    };
    if let (Some(all), true) = (&all, disks.len() > 1) {
        hint.push(format!(
            "{} free across {} disks",
            bytes(all.free),
            disks.len()
        ));
        hint.push(format!("{} used ({}%)", all.in_use(), all.percent()));
    } else {
        hint.push(format!(
            "{} free of {}",
            bytes(shown.free),
            bytes(shown.total)
        ));
        let name = only
            .as_ref()
            .map_or_else(String::new, |name| format!(" · 1 disk · {name}"));
        hint.push(format!("{}% used{name}", shown.percent()));
    }
    if only.is_none() {
        hint.extend(disks.iter().map(|(disk, space)| {
            let ours = if disk.is_vanish_storage == Some(true) {
                " (Vanish)"
            } else {
                ""
            };
            format!(
                "{}{ours}: {} · {}%",
                disk_name(disk),
                space.in_use(),
                space.percent()
            )
        }));
    }
    Some(Gauge {
        label: "Disk",
        used: Some(shown.percent()),
        tone: tone(level),
        value: shown.in_use(),
        hint,
    })
}

/// The rows of one computer.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub fn gauges(sample: &HostResourcesSnapshot, pressure: Option<&HostPressure>) -> Vec<Gauge> {
    let level = |of: fn(&HostPressure) -> Level| pressure.map_or(Level::None, of);
    let cpu = level(|pressure| pressure.cpu);
    let load = sample
        .cpu_utilization
        .map(|share| (share.clamp(0.0, 1.0) * 100.0).round() as u32);
    let memory = level(|pressure| pressure.memory);
    let in_use = Space::new(sample.available_memory_bytes, sample.total_memory_bytes);
    let io = level(|pressure| pressure.io);
    let mut rows = vec![
        Gauge {
            label: "CPU",
            used: load,
            tone: tone(cpu),
            value: load.map_or_else(|| "Unavailable".into(), |load| format!("{load}%")),
            hint: vec![match (cpu, sample.cpu_count) {
                (Level::None, 1) => "1 CPU".into(),
                (Level::None, count) => format!("{count} CPUs"),
                _ => "Some tasks are waiting for a free CPU.".into(),
            }],
        },
        Gauge {
            label: "Memory",
            used: (in_use.total > 0).then(|| in_use.percent()),
            tone: tone(memory),
            value: in_use.in_use(),
            hint: vec![if memory == Level::None {
                format!("{} available", bytes(in_use.free))
            } else {
                "Agents keep waiting while the system frees up memory.".into()
            }],
        },
    ];
    rows.extend(disk(sample, pressure));
    if io != Level::None {
        rows.push(Gauge {
            label: "Disk I/O",
            used: None,
            tone: tone(io),
            value: if io == Level::Severe {
                "High wait time".into()
            } else {
                "Elevated wait time".into()
            },
            hint: vec!["Some tasks are waiting for disk reads or writes.".into()],
        });
    }
    rows
}

/// What a computer is short of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Memory,
    Disk,
    Cpu,
    Io,
}

/// Memory and disk first: without them turns end, an overload only slows them.
const KINDS: [Kind; 4] = [Kind::Memory, Kind::Disk, Kind::Cpu, Kind::Io];

impl Kind {
    const fn level(self, pressure: &HostPressure) -> Level {
        match self {
            Self::Memory => pressure.memory,
            Self::Disk => pressure.disk,
            Self::Cpu => pressure.cpu,
            Self::Io => pressure.io,
        }
    }

    /// When it got bad. A new time is a new problem.
    fn since(self, pressure: &HostPressure) -> Option<u64> {
        let since = pressure.severe_since.as_ref()?;
        match self {
            Self::Memory => since.memory,
            Self::Disk => since.disk,
            Self::Cpu => since.cpu,
            Self::Io => since.io,
        }
    }

    fn title(self, of: Option<&str>) -> String {
        match (self, of) {
            (Self::Memory, None) => "Low on memory".into(),
            (Self::Memory, Some(name)) => format!("{name} is low on memory"),
            (Self::Disk, None) => "Almost out of disk space".into(),
            (Self::Disk, Some(name)) => format!("{name} is almost out of disk space"),
            (Self::Cpu, None) => "Machine overloaded".into(),
            (Self::Cpu, Some(name)) => format!("{name} is overloaded"),
            (Self::Io, None) => "Disk I/O waits".into(),
            (Self::Io, Some(name)) => format!("Disk I/O waits on {name}"),
        }
    }

    fn of_several(self, count: usize) -> String {
        match self {
            Self::Memory => format!("{count} machines are low on memory"),
            Self::Disk => format!("{count} machines are almost out of disk space"),
            Self::Cpu => format!("{count} machines are overloaded"),
            Self::Io => format!("{count} machines have disk I/O waits"),
        }
    }

    fn meaning(self, left: Option<u64>) -> String {
        match self {
            Self::Memory => "Agents keep waiting while the system frees up memory, so they may stop responding. Stopping the largest agent helps the rest.".into(),
            Self::Disk => {
                let left = left.map_or_else(String::new, |left| {
                    format!("{} left where Vanish keeps its data and worktrees. ", bytes(left))
                });
                let full = if left.is_empty() { "the disk" } else { "it" };
                format!("{left}Agents fail once {full} is full. Remove worktrees you no longer need.")
            }
            Self::Cpu => "Some tasks are waiting for a free CPU.".into(),
            Self::Io => "Some tasks are waiting for disk reads or writes.".into(),
        }
    }
}

/// A warning the user does not want to see for now, on this device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hidden {
    pub server: ServerKey,
    pub kind: Kind,
    /// The start of the problem, where the server says it.
    pub since: Option<u64>,
    /// When it may show again; none hides it until the problem ends.
    pub until: Option<i64>,
}

struct Strained<'a> {
    server: &'a ServerSnapshot,
    pressure: &'a HostPressure,
    kinds: Vec<Kind>,
}

/// What the server last said, unless the connection is gone and that is old.
fn current(server: &ServerSnapshot) -> Option<&HostPressure> {
    let config = server.config.as_ref()?;
    (server.connection.phase == Phase::Connected)
        .then_some(config.host_pressure.as_ref())
        .flatten()
}

fn strained<'a>(
    servers: &'a [Arc<ServerSnapshot>],
    hidden: &[Hidden],
    now: i64,
) -> Vec<Strained<'a>> {
    let shows = |server: &ServerKey, pressure: &HostPressure, kind: Kind| {
        !hidden.iter().any(|entry| {
            entry.server == *server
                && entry.kind == kind
                && entry
                    .until
                    .map_or(entry.since == kind.since(pressure), |until| now < until)
        })
    };
    servers
        .iter()
        .filter_map(|server| {
            let pressure = current(server)?;
            let kinds: Vec<Kind> = KINDS
                .into_iter()
                .filter(|kind| kind.level(pressure) == Level::Severe)
                .filter(|kind| shows(&server.key, pressure, *kind))
                .collect();
            (!kinds.is_empty()).then_some(Strained {
                server,
                pressure,
                kinds,
            })
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub title: String,
    pub text: String,
}

/// One of the largest agents of a computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Agent {
    /// None for a process that several chats share.
    pub thread: Option<String>,
    pub name: String,
    /// Memory or processors, whichever is short.
    pub usage: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Machine {
    pub server: ServerKey,
    pub label: String,
    /// What it is short of.
    pub problems: String,
    pub agents: Vec<Agent>,
    /// Its agents can be ended when they no longer answer.
    pub can_stop: bool,
}

/// The computers that need attention, explained once for all of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warning {
    pub title: String,
    pub problems: Vec<Problem>,
    pub machines: Vec<Machine>,
    /// Their servers say when a problem began, so it can be hidden until it ends.
    pub ends: bool,
}

/// Whether agents are compared by processors and not by memory.
fn by_cpu(pressure: &HostPressure) -> bool {
    pressure.cpu > pressure.memory
}

fn usage(agent: &HostPressureAgent, by_cpu: bool) -> String {
    match agent.cpu_cores.filter(|_| by_cpu) {
        Some(cores) => {
            let word = if cores == 1.0 { "core" } else { "cores" };
            format!("{cores} {word}")
        }
        None => bytes(agent.memory_bytes),
    }
}

fn machine(entry: &Strained<'_>) -> Machine {
    let by_cpu = by_cpu(entry.pressure);
    let threads = &entry.server.chats.threads;
    Machine {
        server: entry.server.key.clone(),
        label: entry.server.label.clone(),
        problems: entry
            .kinds
            .iter()
            .map(|kind| kind.title(None))
            .collect::<Vec<_>>()
            .join(" · "),
        agents: entry
            .pressure
            .heaviest_agents
            .iter()
            .map(|agent| {
                let thread = agent.thread_id.as_ref().map(|thread| thread.as_str());
                Agent {
                    name: match thread {
                        Some(thread) => threads
                            .get(thread)
                            .map_or_else(|| agent.agent.clone(), |thread| thread.title.clone()),
                        None => format!("{} (shared)", agent.agent),
                    },
                    thread: thread.map(Into::into),
                    usage: usage(agent, by_cpu),
                }
            })
            .collect(),
        can_stop: entry
            .server
            .config
            .as_ref()
            .is_some_and(|config| config.environment.capabilities.thread_force_stop == Some(true)),
    }
}

/// None while no computer needs attention.
pub fn warning(servers: &[Arc<ServerSnapshot>], hidden: &[Hidden], now: i64) -> Option<Warning> {
    let strained = strained(servers, hidden, now);
    let first = strained.first()?;
    let kind = first.kinds[0];
    let (title, problems) = if strained.len() == 1 {
        let name = Some(first.server.label.as_str());
        let explain = |kind: &Kind| Problem {
            title: kind.title(name),
            text: kind.meaning(first.pressure.disk_free_bytes),
        };
        (kind.title(name), first.kinds.iter().map(explain).collect())
    } else {
        let title = if strained.iter().all(|entry| entry.kinds[0] == kind) {
            kind.of_several(strained.len())
        } else {
            format!("{} machines need attention", strained.len())
        };
        let problems = KINDS
            .into_iter()
            .filter(|kind| strained.iter().any(|entry| entry.kinds.contains(kind)))
            .map(|kind| Problem {
                title: kind.title(None),
                text: kind.meaning(None),
            })
            .collect();
        (title, problems)
    };
    Some(Warning {
        title,
        problems,
        ends: strained
            .iter()
            .all(|entry| entry.pressure.severe_since.is_some()),
        machines: strained.iter().map(machine).collect(),
    })
}

/// The hidden warnings after what shows is hidden as well, until a time or until it ends.
/// `seen` is when it was drawn: what comes back meanwhile was never seen.
pub fn hide(
    servers: &[Arc<ServerSnapshot>],
    hidden: &[Hidden],
    seen: i64,
    now: i64,
    until: Option<i64>,
) -> Vec<Hidden> {
    let added: Vec<Hidden> = strained(servers, hidden, seen)
        .into_iter()
        .flat_map(|entry| {
            let (server, pressure) = (entry.server.key.clone(), entry.pressure);
            entry.kinds.into_iter().map(move |kind| {
                let since = kind.since(pressure);
                Hidden {
                    server: server.clone(),
                    kind,
                    since,
                    // Nobody would say when it ended.
                    until: until.or_else(|| since.is_none().then_some(now + HOUR)),
                }
            })
        })
        .collect();
    let kept = hidden.iter().filter(|entry| {
        entry.until.is_none_or(|until| now < until)
            && !added
                .iter()
                .any(|new| new.server == entry.server && new.kind == entry.kind)
    });
    kept.cloned().chain(added.iter().cloned()).collect()
}

/// The chats whose agents are among the largest on a computer that is short, with a word on each.
pub fn heavy(servers: &[Arc<ServerSnapshot>]) -> Vec<(ChatKey, String)> {
    let threads = servers.iter().filter_map(|server| {
        let pressure = current(server)
            .filter(|pressure| pressure.memory == Level::Severe || pressure.cpu == Level::Severe)?;
        let by_cpu = by_cpu(pressure);
        let trouble = if by_cpu {
            "overloaded"
        } else {
            "low on memory"
        };
        let key = server.key.clone();
        Some(pressure.heaviest_agents.iter().filter_map(move |agent| {
            let chat = ChatKey::new(key.clone(), agent.thread_id.as_ref()?.as_str());
            let usage = usage(agent, by_cpu);
            let note = format!(
                "Using {usage} while this machine is {trouble}. Stopping it helps the rest."
            );
            Some((chat, note))
        }))
    });
    threads.flatten().collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::{ChatList, ConnectionStatus};

    const GIB: u64 = 1024 * 1024 * 1024;

    fn pressure(change: serde_json::Value) -> HostPressure {
        let mut value = json!({
            "memory": "none", "cpu": "none", "io": "none", "disk": "none",
            "diskFreeBytes": null, "heaviestAgents": [], "severeSince": {},
        });
        for (key, part) in change.as_object().unwrap() {
            value[key] = part.clone();
        }
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn sizes_are_rounded_before_their_unit_is_chosen() {
        let shown = [840, 1024 * 1024 - 400, 10 * GIB, 512 * GIB].map(bytes);
        assert_eq!(shown, ["840 B", "1.00 MB", "10.0 GB", "512 GB"]);
    }

    #[test]
    fn a_full_disk_says_what_is_left_where_the_data_is() {
        let sample: HostResourcesSnapshot = serde_json::from_value(json!({
            "sampledAt": 1, "cpuUtilization": 0.374, "cpuCount": 8,
            "availableMemoryBytes": 8 * GIB, "totalMemoryBytes": 32 * GIB,
            "diskFreeBytes": 4 * GIB, "diskTotalBytes": 400 * GIB,
            "disks": [
                { "mount": "C:\\", "label": "Windows", "freeBytes": 4 * GIB, "totalBytes": 400 * GIB, "isVanishStorage": true },
                { "mount": "D:\\", "freeBytes": 96 * GIB, "totalBytes": 100 * GIB },
            ],
        }))
        .unwrap();
        let severe = pressure(json!({ "disk": "severe", "diskFreeBytes": 3 * GIB }));
        let rows = gauges(&sample, Some(&severe));
        let values: Vec<_> = rows
            .iter()
            .map(|row| (row.label, row.value.as_str()))
            .collect();
        assert_eq!(
            values,
            [
                ("CPU", "37%"),
                ("Memory", "24.0 GB / 32.0 GB"),
                ("Disk", "396 GB / 400 GB")
            ]
        );
        assert_eq!(rows[2].tone, Some(Tone::Error));
        assert_eq!(
            rows[2].hint,
            [
                "Almost out of disk space · 3.00 GB free",
                "Agents fail once the disk is full. Free space or remove unused worktrees.",
                "100 GB free across 2 disks",
                "400 GB / 500 GB used (80%)",
                "Windows (C:) (Vanish): 396 GB / 400 GB · 99%",
                "D:: 4.00 GB / 100 GB · 4%",
            ]
        );
    }

    fn server(pressure: &serde_json::Value) -> ServerSnapshot {
        let config = include_str!("../../tests/fixtures/server-config.json");
        let mut config: serde_json::Value = serde_json::from_str(config).unwrap();
        config["hostPressure"] = pressure.clone();
        ServerSnapshot {
            key: ServerKey::new("home"),
            label: "Studio".to_owned(),
            this_machine: true,
            url: String::new(),
            connection: ConnectionStatus {
                phase: Phase::Connected,
                ..ConnectionStatus::default()
            },
            config: Some(Arc::new(serde_json::from_value(config).unwrap())),
            chats: ChatList::default(),
            clock_ahead: 0,
            notifications_error: None,
            ports: Vec::new(),
        }
    }

    #[test]
    fn a_warning_hidden_until_it_ends_comes_back_with_the_next_problem() {
        let since = |since: u64| {
            let short = pressure(json!({ "memory": "severe", "severeSince": { "memory": since } }));
            [Arc::new(server(&serde_json::to_value(short).unwrap()))]
        };
        let first = since(100);
        let shown = warning(&first, &[], 200).unwrap();
        assert_eq!(shown.title, "Studio is low on memory");
        assert!(shown.ends);
        let hidden = hide(&first, &[], 200, 200, None);
        assert_eq!(warning(&first, &hidden, HOUR * 9), None);
        assert!(warning(&since(300), &hidden, 400).is_some());

        let hour = hide(&first, &hidden, 200, 200, Some(200 + HOUR));
        assert_eq!(hour, hidden, "what is hidden already was not seen");
        let hour = hide(&first, &[], 200, 200, Some(200 + HOUR));
        assert_eq!(warning(&since(300), &hour, HOUR), None);
        assert!(warning(&first, &hour, 200 + HOUR).is_some());
    }
}
