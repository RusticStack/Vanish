//! Processors, memory and stalls from `/proc` and the control groups (version 2). Blocking.

use std::fs::read_to_string;
use std::sync::OnceLock;
use std::time::Instant;

use super::AgentGroups;
use super::cpu::{Limit, Reading};
use super::pressure::{SHORT_MEMORY_SHARE, Sample};

fn read(path: &str) -> String {
    read_to_string(path).unwrap_or_default()
}

/// The number behind `key` at the start of a line.
fn number(text: &str, key: &str) -> Option<u64> {
    let rest = text
        .lines()
        .find_map(|line| line.strip_prefix(key)?.strip_prefix([' ', ':', '\t']))?;
    rest.split_whitespace().next()?.parse().ok()
}

fn single(path: &str) -> Option<u64> {
    read(path).trim().parse().ok()
}

/// Where the version 2 groups are. A hybrid system keeps version 1 at `/sys/fs/cgroup`.
fn root() -> &'static str {
    static ROOT: OnceLock<String> = OnceLock::new();
    ROOT.get_or_init(|| {
        const USUAL: &str = "/sys/fs/cgroup";
        let mountinfo = read("/proc/self/mountinfo");
        let mounts: Vec<&str> = mountinfo
            .lines()
            .filter(|line| line.contains(" - cgroup2 "))
            .filter_map(|line| line.split(' ').nth(4))
            .collect();
        let found = if mounts.contains(&USUAL) {
            USUAL
        } else {
            mounts.first().unwrap_or(&USUAL)
        };
        found.to_string()
    })
}

/// The group of this server and those above it, innermost first, as full paths.
fn own_groups() -> Vec<String> {
    let groups = read("/proc/self/cgroup");
    let Some(path) = groups.lines().find_map(|line| line.strip_prefix("0::")) else {
        return Vec::new();
    };
    let mut path = path.trim_end_matches('/');
    let mut paths = vec![format!("{}{path}", root())];
    while let Some((parent, _)) = path.rsplit_once('/') {
        path = parent;
        paths.push(format!("{}{path}", root()));
    }
    paths
}

fn cpu_limit(group: &str) -> Option<Limit> {
    let text = read(&format!("{group}/cpu.max"));
    let (quota, period) = text.trim().split_once(' ')?;
    let cores = quota.parse::<f64>().ok()? / period.parse::<f64>().ok()?;
    Some(Limit {
        group: group.to_owned(),
        cores,
        used_micros: number(&read(&format!("{group}/cpu.stat")), "usage_usec"),
    })
}

/// Reads `0-3,8`.
fn cpu_list(list: &str) -> Option<Vec<u32>> {
    let mut cpus = Vec::new();
    for range in list.split(',') {
        let (first, last) = range
            .trim()
            .split_once('-')
            .unwrap_or((range.trim(), range.trim()));
        cpus.extend(first.parse::<u32>().ok()?..=last.parse().ok()?);
    }
    Some(cpus)
}

pub(crate) fn cpu() -> Option<Reading> {
    let status = read("/proc/self/status");
    let allowed = status
        .lines()
        .find_map(|line| line.strip_prefix("Cpus_allowed_list:"));
    let allowed = allowed.and_then(cpu_list);
    let mut reading = Reading {
        idle: 0,
        total: 0,
        count: 0,
        ids: Vec::new(),
        limits: own_groups()
            .iter()
            .filter_map(|group| cpu_limit(group))
            .collect(),
        at: Instant::now(),
    };
    for line in read("/proc/stat").lines() {
        let Some((id, times)) = line
            .strip_prefix("cpu")
            .and_then(|rest| rest.split_once(' '))
        else {
            continue;
        };
        let Ok(id) = id.parse::<u32>() else {
            continue;
        };
        if allowed
            .as_ref()
            .is_some_and(|allowed| !allowed.contains(&id))
        {
            continue;
        }
        // user nice system idle iowait irq softirq steal; guest time is part of user.
        let times: Vec<u64> = times
            .split_whitespace()
            .take(8)
            .filter_map(|t| t.parse().ok())
            .collect();
        reading.idle += times.iter().skip(3).take(2).sum::<u64>();
        reading.total += times.iter().sum::<u64>();
        reading.count += 1;
        reading.ids.push(id);
    }
    (reading.count > 0).then_some(reading)
}

/// Total and available bytes for this server and its agents.
pub(super) fn memory(agents: Option<&AgentGroups>) -> Option<(u64, u64)> {
    let meminfo = read("/proc/meminfo");
    let mut total = number(&meminfo, "MemTotal")? * 1024;
    let mut available = number(&meminfo, "MemAvailable")? * 1024;
    let groups = own_groups();
    if let Some(own) = groups.first() {
        // Agents in a slice outside this server's group are not held by its limit.
        let agents_are_outside = agents.is_some_and(|agents| {
            !format!("{}{}/", root(), agents.slice).starts_with(&format!("{own}/"))
        });
        let limit = single(&format!("{own}/memory.max")).filter(|_| !agents_are_outside);
        // Without the usage, a small total would read as an empty group.
        if let (Some(limit), Some(used)) = (limit, single(&format!("{own}/memory.current"))) {
            total = total.min(limit);
            available = available.min(limit.saturating_sub(used.saturating_sub(file_cache(own))));
        }
    }
    Some((total, available.min(total)))
}

/// File cache that the kernel takes back before it enforces a limit.
fn file_cache(group: &str) -> u64 {
    number(&read(&format!("{group}/memory.stat")), "inactive_file").unwrap_or(0)
}

/// The lower of the limits where the kernel slows the group down and where it kills.
fn memory_limit(group: &str) -> Option<u64> {
    let limit = |file: &str| single(&format!("{group}/{file}"));
    [limit("memory.high"), limit("memory.max")]
        .into_iter()
        .flatten()
        .min()
}

fn available_share(groups: &[String]) -> Option<f64> {
    let meminfo = read("/proc/meminfo");
    let available = number(&meminfo, "MemAvailable")?;
    let total = number(&meminfo, "MemTotal")?;
    if total == 0 || available > total {
        return None;
    }
    let mut lowest = available as f64 / total as f64;
    for group in groups {
        let Some(limit) = memory_limit(group) else {
            continue;
        };
        let used = single(&format!("{group}/memory.current"))?.saturating_sub(file_cache(group));
        let share = limit.saturating_sub(used) as f64 / limit.max(1) as f64;
        lowest = lowest.min(share);
    }
    Some(lowest)
}

/// A pressure file's average, such as `full … avg10=1.50`.
fn stall(text: &str, kind: &str, window: &str) -> Option<f64> {
    let line = text
        .lines()
        .find_map(|line| line.strip_prefix(kind)?.strip_prefix(' '))?;
    let average = line
        .split(' ')
        .find_map(|field| field.strip_prefix(window)?.strip_prefix('='))?;
    average.parse().ok()
}

/// Everything of a sample but the idle processors and the disk.
pub(super) fn stalls(agents: Option<&AgentGroups>, protected: bool) -> Sample {
    // Without a slice of their own, agents run in the group of this server.
    let own = if agents.is_none() {
        own_groups()
    } else {
        Vec::new()
    };
    let slice = agents.map(|agents| format!("{}{}", root(), agents.slice));
    let or_host = |group: Option<&String>, file: &str| {
        let text = group
            .map(|group| read(&format!("{group}/{file}.pressure")))
            .unwrap_or_default();
        if text.is_empty() {
            read(&format!("/proc/pressure/{file}"))
        } else {
            text
        }
    };
    let memory = or_host(own.first(), "memory");
    // The computer's count includes threads that wait on an idle io_uring.
    let io = or_host(slice.as_ref().or(own.first()), "io");
    let of_agents = slice
        .as_ref()
        .map(|slice| read(&format!("{slice}/memory.pressure")));
    let cpu_some = stall(&read("/proc/pressure/cpu"), "some", "avg60");
    let load = || {
        let load = read("/proc/loadavg")
            .split(' ')
            .next()?
            .parse::<f64>()
            .ok()?;
        let count = std::thread::available_parallelism().map_or(1, usize::from);
        Some(load / count as f64)
    };
    let mut groups = own;
    let mut io_full = stall(&io, "full", "avg60");
    if protected {
        if let Some(slice) = &slice {
            groups = own_groups();
            groups.push(slice.clone());
        }
        let host_io = stall(&read("/proc/pressure/io"), "full", "avg10");
        io_full = host_io.into_iter().chain(io_full).reduce(f64::max);
    }
    Sample {
        protected: false,
        disk_queue: None,
        memory_some: stall(&memory, "some", "avg10"),
        memory_full: stall(&memory, "full", "avg10"),
        agents_memory_full: of_agents.and_then(|text| stall(&text, "full", "avg10")),
        memory_available_share: available_share(&groups),
        cpu_some,
        io_full,
        load_per_cpu: if cpu_some.is_none() { load() } else { None },
        cpu_idle: None,
        disk: None,
        agents_hold_cache: slice.is_some_and(|slice| {
            let used = || {
                Some(single(&format!("{slice}/memory.current"))?.saturating_sub(file_cache(&slice)))
            };
            let limit = memory_limit(&slice).filter(|limit| *limit > 0);
            limit.zip(used()).is_some_and(|(limit, used)| {
                (used as f64) / (limit as f64) < 1.0 - SHORT_MEMORY_SHARE
            })
        }),
    }
}

/// Processor time of a group so far, in microseconds.
pub(super) fn group_cpu(group: &str) -> Option<u64> {
    number(&read(&format!("{}{group}/cpu.stat", root())), "usage_usec")
}

/// What ending a group frees: its memory without the cache the kernel takes back by itself.
pub(super) fn group_memory(group: &str) -> u64 {
    let stat = read(&format!("{}{group}/memory.stat", root()));
    let part = |key| number(&stat, key).unwrap_or(0);
    let cache = part("inactive_file") + part("active_file") + part("slab_reclaimable");
    let current = single(&format!("{}{group}/memory.current", root())).unwrap_or(0);
    // The files are read one after the other, and the cache can shrink in between.
    part("anon").max(current.saturating_sub(cache))
}
