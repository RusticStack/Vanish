//! How short the computer is of memory, processors and disk, with steps that do not flicker.

use vanish_contracts::{
    HostPressure, HostPressureAgent, HostPressureLevel as Level, HostPressureSevereSince,
};

use crate::disk::DiskSpace;

/// A level is left only well below where it was entered.
const EXIT_RATIO: f64 = 0.4;
const BUSY_CPU_IDLE: f64 = 0.1;
pub(super) const SHORT_MEMORY_SHARE: f64 = 0.1;
/// Below a quarter of a processor is idle noise.
const MIN_CPU_CORES: f64 = 0.25;
const HEAVIEST_AGENTS: usize = 3;
/// A kind that stays unreadable this often must not keep its warning.
const MAX_UNREAD: u32 = 6;
/// After a longer pause a problem may have gone and come back.
const EPISODE_GAP_MS: u64 = 30_000;
const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Levels {
    pub(super) memory: Level,
    pub(super) cpu: Level,
    pub(super) io: Level,
    pub(super) disk: Level,
}

pub(super) const CALM: Levels = Levels {
    memory: Level::None,
    cpu: Level::None,
    io: Level::None,
    disk: Level::None,
};

/// Shares are 0 to 1, stalls are the kernel's percentages of time that work waited.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Sample {
    pub(super) memory_some: Option<f64>,
    pub(super) memory_full: Option<f64>,
    pub(super) agents_memory_full: Option<f64>,
    pub(super) memory_available_share: Option<f64>,
    /// Over a minute, so that the burst of a build is no overload.
    pub(super) cpu_some: Option<f64>,
    pub(super) io_full: Option<f64>,
    /// Where the kernel does not count stalls.
    pub(super) load_per_cpu: Option<f64>,
    pub(super) cpu_idle: Option<f64>,
    pub(super) disk: Option<DiskSpace>,
    /// The agents' memory is mostly file cache that the kernel can take back.
    pub(super) agents_hold_cache: bool,
}

/// `Level` is ordered from none to severe.
fn grade(previous: Level, value: Option<f64>, elevated: f64, severe: f64) -> Level {
    let Some(value) = value else {
        return Level::None;
    };
    let holds = |level, threshold: f64| {
        let entered = previous >= level;
        value
            >= if entered {
                threshold * EXIT_RATIO
            } else {
                threshold
            }
    };
    if holds(Level::Severe, severe) {
        Level::Severe
    } else if holds(Level::Elevated, elevated) {
        Level::Elevated
    } else {
        Level::None
    }
}

pub(super) fn cpu_stall_level(previous: Level, some: f64) -> Level {
    grade(previous, Some(some), 25.0, 60.0)
}

/// Waiting work means too few processors only while they are nearly all busy: load also counts
/// waits for a disk, and stalls count groups that are held at their own limit.
fn while_busy(previous: Level, level: Level, idle: f64) -> Level {
    let busy = |at| {
        let entered = previous >= at;
        idle < if entered {
            BUSY_CPU_IDLE / EXIT_RATIO
        } else {
            BUSY_CPU_IDLE
        }
    };
    if level == Level::Severe && busy(Level::Severe) {
        Level::Severe
    } else if level != Level::None && busy(Level::Elevated) {
        Level::Elevated
    } else {
        Level::None
    }
}

pub(super) fn disk_level(previous: Level, space: DiskSpace) -> Level {
    let (free, total) = (space.free_bytes as f64, space.total_bytes as f64);
    let below = |level, limit: f64| {
        let entered = previous >= level;
        free < if entered { limit * 1.25 } else { limit }
    };
    if below(Level::Severe, (5.0 * GIB).min(total * 0.05)) {
        Level::Severe
    } else if below(Level::Elevated, (20.0 * GIB).min(total * 0.15)) {
        Level::Elevated
    } else {
        Level::None
    }
}

/// The volume that is shortest of space, so that a large one does not hide a small full one.
pub(super) fn shortest(
    previous: Level,
    volumes: impl IntoIterator<Item = Option<DiskSpace>>,
) -> Option<DiskSpace> {
    let key = |space: &DiskSpace| {
        (
            std::cmp::Reverse(disk_level(previous, *space)),
            space.free_bytes,
        )
    };
    volumes.into_iter().flatten().min_by_key(key)
}

/// A kind that cannot be read keeps its level.
fn next(previous: Levels, sample: &Sample) -> Levels {
    let is_read = [
        sample.memory_some,
        sample.memory_full,
        sample.agents_memory_full,
    ]
    .iter()
    .any(Option::is_some);
    // The computer's stalls also rise for a stranger's group at its own limit, so they count only
    // while memory is short. The agents are slowed down first and get wider limits.
    let is_short = sample
        .memory_available_share
        .is_none_or(|share| share < SHORT_MEMORY_SHARE);
    let host = if is_short {
        Level::max(
            grade(previous.memory, sample.memory_some, 10.0, f64::INFINITY),
            grade(previous.memory, sample.memory_full, 2.0, 10.0),
        )
    } else {
        Level::None
    };
    let agents = grade(previous.memory, sample.agents_memory_full, 5.0, 20.0);
    let cpu = match (sample.cpu_some, sample.load_per_cpu, sample.cpu_idle) {
        (Some(some), _, idle) => {
            let level = cpu_stall_level(previous.cpu, some);
            idle.map_or(level, |idle| while_busy(previous.cpu, level, idle))
        }
        (_, Some(load), Some(idle)) => while_busy(
            previous.cpu,
            grade(previous.cpu, Some(load), 1.5, 3.0),
            idle,
        ),
        _ => previous.cpu,
    };
    Levels {
        memory: if is_read {
            Level::max(host, agents)
        } else {
            previous.memory
        },
        cpu,
        io: match sample.io_full {
            Some(_) => grade(previous.io, sample.io_full, 10.0, 30.0),
            _ => previous.io,
        },
        disk: sample
            .disk
            .map_or(previous.disk, |space| disk_level(previous.disk, space)),
    }
}

/// The levels and what they need from the samples before.
pub(super) struct Tracker {
    pub(super) levels: Levels,
    unread: [u32; 4],
    severe_since: HostPressureSevereSince,
    sampled_at_ms: Option<u64>,
}

impl Default for Tracker {
    fn default() -> Self {
        Self {
            levels: CALM,
            unread: [0; 4],
            severe_since: no_severe(),
            sampled_at_ms: None,
        }
    }
}

fn no_severe() -> HostPressureSevereSince {
    HostPressureSevereSince {
        memory: None,
        disk: None,
        cpu: None,
        io: None,
    }
}

impl Tracker {
    pub(super) fn grade(&mut self, sample: &Sample, now_ms: u64) -> Levels {
        let memory = sample
            .memory_some
            .or(sample.memory_full)
            .or(sample.agents_memory_full);
        let has_load = sample.load_per_cpu.is_some() && sample.cpu_idle.is_some();
        let is_read = [
            memory.is_some(),
            sample.cpu_some.is_some() || has_load,
            sample.io_full.is_some(),
            sample.disk.is_some(),
        ];
        for (unread, is_read) in self.unread.iter_mut().zip(is_read) {
            *unread = if is_read { 0 } else { unread.saturating_add(1) };
        }
        let mut levels = next(self.levels, sample);
        let has_room = sample
            .memory_available_share
            .is_some_and(|share| share >= SHORT_MEMORY_SHARE);
        if levels.memory == Level::Elevated && sample.agents_hold_cache && has_room {
            levels.memory = Level::None;
        }
        let kinds = [
            &mut levels.memory,
            &mut levels.cpu,
            &mut levels.io,
            &mut levels.disk,
        ];
        for (level, unread) in kinds.into_iter().zip(self.unread) {
            if unread >= MAX_UNREAD {
                *level = Level::None;
            }
        }
        let was_watched = self
            .sampled_at_ms
            .is_some_and(|before| now_ms.saturating_sub(before) <= EPISODE_GAP_MS);
        let since = |level, before: Option<u64>| {
            (level == Level::Severe).then(|| before.filter(|_| was_watched).unwrap_or(now_ms))
        };
        self.severe_since = HostPressureSevereSince {
            memory: since(levels.memory, self.severe_since.memory),
            disk: since(levels.disk, self.severe_since.disk),
            cpu: since(levels.cpu, self.severe_since.cpu),
            io: since(levels.io, self.severe_since.io),
        };
        self.sampled_at_ms = Some(now_ms);
        self.levels = levels;
        levels
    }

    pub(super) fn report(
        &self,
        disk: Option<DiskSpace>,
        agents: Vec<HostPressureAgent>,
    ) -> HostPressure {
        let Levels {
            memory,
            cpu,
            io,
            disk: disk_level,
        } = self.levels;
        HostPressure {
            memory,
            cpu,
            io,
            disk: disk_level,
            disk_free_bytes: disk
                .filter(|_| disk_level != Level::None)
                .map(|space| round_coarsely(space.free_bytes)),
            heaviest_agents: heaviest(agents, cpu > memory),
            mac_os_memory: None,
            severe_since: Some(self.severe_since.clone()),
        }
    }
}

/// Up to an eighth more, so that ordinary growth is no news.
fn round_coarsely(bytes: u64) -> u64 {
    if bytes == 0 {
        return 0;
    }
    let step = 1u64 << bytes.ilog2().saturating_sub(3).max(20);
    bytes.div_ceil(step).saturating_mul(step)
}

fn round_cores(cores: f64) -> f64 {
    if cores < MIN_CPU_CORES {
        0.0
    } else if cores < 2.0 {
        (cores * 2.0).round() / 2.0
    } else {
        cores.round()
    }
}

/// Ranked by the exact numbers; rounded ones would tie.
fn heaviest(mut agents: Vec<HostPressureAgent>, by_cpu: bool) -> Vec<HostPressureAgent> {
    let cores = |agent: &HostPressureAgent| agent.cpu_cores.unwrap_or(0.0);
    if by_cpu {
        agents.retain(|agent| cores(agent) >= MIN_CPU_CORES);
        agents.sort_by(|a, b| cores(b).total_cmp(&cores(a)));
    } else {
        agents.retain(|agent| agent.memory_bytes > 0);
        agents.sort_by_key(|agent| std::cmp::Reverse(agent.memory_bytes));
    }
    agents.truncate(HEAVIEST_AGENTS);
    for agent in &mut agents {
        agent.memory_bytes = round_coarsely(agent.memory_bytes);
        agent.cpu_cores = agent.cpu_cores.map(round_cores);
    }
    agents
}

#[cfg(test)]
mod tests {
    use super::*;

    fn space(free_gib: f64, total_gib: f64) -> Option<DiskSpace> {
        Some(DiskSpace {
            free_bytes: (free_gib * GIB) as u64,
            total_bytes: (total_gib * GIB) as u64,
        })
    }

    #[test]
    fn a_level_is_left_later_than_it_was_entered() {
        let mut tracker = Tracker::default();
        let mut level = |free| {
            let sample = Sample {
                disk: space(free, 1000.0),
                ..Sample::default()
            };
            tracker.grade(&sample, 1_000).disk
        };
        let levels = [21.0, 19.0, 24.0, 26.0, 4.0, 6.0, 7.0].map(&mut level);
        assert_eq!(
            levels,
            [
                Level::None,
                Level::Elevated,
                Level::Elevated,
                Level::None,
                Level::Severe,
                Level::Severe,
                Level::Elevated
            ]
        );

        let stall = |previous, some, idle| {
            let previous = Levels {
                cpu: previous,
                ..CALM
            };
            let sample = Sample {
                cpu_some: Some(some),
                cpu_idle: Some(idle),
                ..Sample::default()
            };
            next(previous, &sample).cpu
        };
        // Stalls with idle processors are somebody's own limit.
        assert_eq!(stall(Level::None, 70.0, 0.5), Level::None);
        assert_eq!(stall(Level::None, 70.0, 0.05), Level::Severe);
        assert_eq!(stall(Level::Severe, 30.0, 0.2), Level::Severe);
        assert_eq!(stall(Level::Severe, 30.0, 0.3), Level::None);
    }

    #[test]
    fn memory_stalls_count_only_while_memory_is_short() {
        let sample = |share| Sample {
            memory_full: Some(12.0),
            memory_available_share: Some(share),
            ..Sample::default()
        };
        assert_eq!(next(CALM, &sample(0.5)).memory, Level::None);
        assert_eq!(next(CALM, &sample(0.05)).memory, Level::Severe);
    }

    #[test]
    fn a_kind_that_can_no_longer_be_read_stops_warning() {
        let mut tracker = Tracker::default();
        let full = Sample {
            disk: space(1.0, 1000.0),
            ..Sample::default()
        };
        tracker.grade(&full, 1_000);
        tracker.grade(&full, 6_000);
        assert_eq!(
            tracker
                .report(full.disk, Vec::new())
                .severe_since
                .unwrap()
                .disk,
            Some(1_000)
        );
        let unread: Vec<_> = (0..6)
            .map(|_| tracker.grade(&Sample::default(), 7_000).disk)
            .collect();
        assert_eq!(
            unread,
            [
                Level::Severe,
                Level::Severe,
                Level::Severe,
                Level::Severe,
                Level::Severe,
                Level::None
            ]
        );
        // Nobody watched for a while, so this is another shortage.
        tracker.grade(&full, 8_000);
        tracker.grade(&full, 60_000);
        assert_eq!(
            tracker
                .report(full.disk, Vec::new())
                .severe_since
                .unwrap()
                .disk,
            Some(60_000)
        );
    }

    #[test]
    fn the_smallest_free_volume_does_not_hide_behind_a_large_one() {
        let volumes = [
            space(30.0, 4000.0),
            None,
            space(31.0, 40.0),
            space(4.0, 100.0),
        ];
        assert_eq!(shortest(Level::None, volumes), space(4.0, 100.0));
        assert_eq!(
            round_coarsely(9 * 1024 * 1024 * 1024 + 1),
            10 * 1024 * 1024 * 1024
        );
    }
}
