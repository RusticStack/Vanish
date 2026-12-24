//! What this server and everything it started use, and ending one of those processes.

pub(crate) mod collect;
mod history;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use tokio::time::MissedTickBehavior;
use vanish_contracts::{
    BackgroundBooleanState, EffectOption, HostPowerSnapshot, HostPowerSource,
    HostPowerThermalState, ResourceAttributionSnapshot, ResourceTelemetryAggregate,
    ResourceTelemetryGroups, ResourceTelemetryHealth, ResourceTelemetryHistory,
    ResourceTelemetryHistoryInput, ResourceTelemetryIoSemantics, ResourceTelemetryProcess,
    ResourceTelemetryProcessCategory, ResourceTelemetryProcessIdentity,
    ResourceTelemetryRetryResult, ResourceTelemetrySnapshot, ResourceTelemetrySourceHealth,
    ResourceTelemetrySourceStatus, ServerProcessDiagnosticsEntry, ServerProcessDiagnosticsResult,
    ServerProcessDiagnosticsResultError, ServerProcessResourceHistoryBucket,
    ServerProcessResourceHistoryFailureTag, ServerProcessResourceHistoryInput,
    ServerProcessResourceHistoryResult, ServerProcessResourceHistoryResultError,
    ServerProcessResourceHistorySummary, ServerProcessSignal, ServerSignalProcessInput,
    ServerSignalProcessResult,
};

use crate::live::{Live, Watch};
use crate::time::{date, now_ms};
use collect::{Collected, Identity, Reading};
use history::{Context, History, Row};

const INTERVAL: Duration = Duration::from_secs(1);
/// Counters further apart than this say nothing about now.
const MAX_GAP_MS: u64 = 30_000;
/// Between the two readings that a CPU share needs when nothing was read lately.
const PAIR_GAP: Duration = Duration::from_millis(200);
const IO_SEMANTICS: ResourceTelemetryIoSemantics = if cfg!(windows) {
    ResourceTelemetryIoSemantics::AllIo
} else {
    ResourceTelemetryIoSemantics::Storage
};

/// The processes of this server. Clones share one history. Nothing is read unless somebody
/// watches or asks.
#[derive(Clone)]
pub struct Processes {
    shared: Arc<Shared>,
}

struct Shared {
    root: u32,
    /// One reading at a time, so that every one has the one before it to compare with.
    reading: Mutex<()>,
    state: Mutex<State>,
    live: Arc<Live<ResourceTelemetrySnapshot>>,
}

#[derive(Default)]
struct State {
    /// The processes of the last reading and when it was.
    known: HashMap<Identity, Known>,
    read_at_ms: Option<u64>,
    counters: Counters,
    history: History,
    error: Option<String>,
    cost: Duration,
    counts: Counts,
    latest: Option<Arc<ResourceTelemetrySnapshot>>,
}

struct Known {
    name: Arc<str>,
    label: Arc<str>,
    cpu_ms: u64,
    read_bytes: u64,
    written_bytes: u64,
    peak_resident_bytes: u64,
    first_seen_ms: u64,
}

#[derive(Default)]
struct Counters {
    cpu_ms: u64,
    read_bytes: u64,
    written_bytes: u64,
    starts: u64,
    exits: u64,
}

#[derive(Default)]
struct Counts {
    scanned: usize,
    retained: usize,
    inaccessible: usize,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Default for Processes {
    fn default() -> Self {
        Self::new()
    }
}

impl Processes {
    #[must_use]
    pub fn new() -> Self {
        Self::below(std::process::id())
    }

    fn below(root: u32) -> Self {
        Self {
            shared: Arc::new(Shared {
                root,
                reading: Mutex::new(()),
                state: Mutex::default(),
                live: Live::new(),
            }),
        }
    }

    /// A reading every second for as long as the watch lives (`subscribeResourceTelemetry`).
    #[must_use]
    pub fn watch(&self) -> Watch<ResourceTelemetrySnapshot> {
        let this = self.clone();
        self.shared.live.watch(|publish| async move {
            let mut interval = tokio::time::interval(INTERVAL);
            interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
            loop {
                interval.tick().await;
                let (snapshot, _) = this.refresh().await;
                publish.send_replace(Some(snapshot));
            }
        })
    }

    /// `server.getProcessDiagnostics`
    pub async fn diagnostics(&self) -> ServerProcessDiagnosticsResult {
        let (snapshot, _) = self.refresh().await;
        let processes: Vec<ServerProcessDiagnosticsEntry> = snapshot
            .processes
            .iter()
            .filter(|process| process.category != ResourceTelemetryProcessCategory::Server)
            .map(|process| ServerProcessDiagnosticsEntry {
                pid: process.identity.pid,
                start_time_ms: process.identity.start_time_ms,
                ppid: process.ppid,
                pgid: EffectOption(None),
                status: process.status.clone(),
                cpu_percent: process.cpu_percent,
                rss_bytes: process.resident_bytes,
                elapsed: elapsed(process.run_time_ms),
                command: display_name(&process.command),
                name: Some(display_name(&process.command)),
                depth: process.depth.saturating_sub(1),
                child_pids: process.child_pids.clone(),
            })
            .collect();
        ServerProcessDiagnosticsResult {
            server_pid: self.shared.root.into(),
            read_at: snapshot.read_at,
            process_count: processes.len() as u64,
            total_rss_bytes: processes.iter().map(|process| process.rss_bytes).sum(),
            total_cpu_percent: processes.iter().map(|process| process.cpu_percent).sum(),
            processes,
            error: EffectOption(
                self.error()
                    .map(|message| ServerProcessDiagnosticsResultError { message }),
            ),
        }
    }

    /// Signals a process below this server, and never another one (`server.signalProcess`).
    pub async fn signal(&self, input: ServerSignalProcessInput) -> ServerSignalProcessResult {
        let refused = self.try_signal(&input).await.err();
        ServerSignalProcessResult {
            pid: input.pid,
            signal: input.signal,
            signaled: refused.is_none(),
            message: EffectOption(refused),
        }
    }

    async fn try_signal(&self, input: &ServerSignalProcessInput) -> Result<(), String> {
        let pid = input.pid;
        if pid == u64::from(self.shared.root) || pid == u64::from(std::process::id()) {
            return Err("Refusing to signal the Vanish server process.".to_owned());
        }
        let (snapshot, is_fresh) = self.refresh().await;
        if !is_fresh {
            return Err(format!(
                "Could not refresh process {pid}; refusing to signal a stale identity."
            ));
        }
        let selected = snapshot.processes.iter().find(|process| {
            process.identity.pid == pid && process.identity.start_time_ms == input.start_time_ms
        });
        let identity = selected.and_then(|process| {
            Some(Identity {
                pid: u32::try_from(process.identity.pid).ok()?,
                start_ms: process.identity.start_time_ms,
            })
        });
        let Some(identity) = identity else {
            return Err(format!(
                "Process {pid} no longer matches the selected process identity."
            ));
        };
        let kill = input.signal == ServerProcessSignal::Sigkill;
        collect::signal(identity, kill).map_err(|error| {
            tracing::warn!(pid, %error, "could not signal a process");
            format!(
                "Failed to signal process {pid} with {}.",
                input.signal.as_str()
            )
        })
    }

    /// `server.getResourceTelemetryHistory`
    #[must_use]
    pub fn history(&self, input: &ResourceTelemetryHistoryInput) -> ResourceTelemetryHistory {
        let state = lock(&self.shared.state);
        let context = Context {
            now_ms: now_ms(),
            server_pid: self.shared.root,
            sample_interval_ms: self.interval_ms(),
            io_semantics: IO_SEMANTICS,
            health: state.health(),
        };
        state.history.read(input, context)
    }

    /// The same history in the older form (`server.getProcessResourceHistory`).
    #[must_use]
    pub fn process_history(
        &self,
        input: &ServerProcessResourceHistoryInput,
    ) -> ServerProcessResourceHistoryResult {
        let history = self.history(&ResourceTelemetryHistoryInput {
            window_ms: input.window_ms,
            bucket_ms: input.bucket_ms,
            since_timestamp: input.since_timestamp,
        });
        let top_processes: Vec<ServerProcessResourceHistorySummary> = history
            .top_processes
            .into_iter()
            .map(|process| ServerProcessResourceHistorySummary {
                process_key: format!(
                    "{}:{}",
                    process.identity.pid, process.identity.start_time_ms
                ),
                pid: process.identity.pid,
                ppid: process.ppid,
                command: display_name(&process.command),
                name: Some(display_name(&process.command)),
                depth: process.depth,
                is_server_root: process.category == ResourceTelemetryProcessCategory::Server,
                first_seen_at: process.first_seen_at,
                last_seen_at: process.last_seen_at,
                current_cpu_percent: process.current_cpu_percent,
                avg_cpu_percent: process.avg_cpu_percent,
                max_cpu_percent: process.max_cpu_percent,
                cpu_seconds_approx: process.cpu_time_ms as f64 / 1_000.0,
                current_rss_bytes: process.current_rss_bytes,
                max_rss_bytes: process.peak_rss_bytes,
                sample_count: process.sample_count,
            })
            .collect();
        ServerProcessResourceHistoryResult {
            read_at: history.read_at,
            window_ms: history.window_ms,
            bucket_ms: history.bucket_ms,
            sample_interval_ms: history.sample_interval_ms,
            retained_sample_count: history.retained_sample_count,
            total_cpu_seconds_approx: top_processes.iter().map(|p| p.cpu_seconds_approx).sum(),
            buckets: history
                .buckets
                .into_iter()
                .map(|bucket| ServerProcessResourceHistoryBucket {
                    started_at: bucket.started_at,
                    ended_at: bucket.ended_at,
                    avg_cpu_percent: bucket.avg_cpu_percent,
                    max_cpu_percent: bucket.max_cpu_percent,
                    max_rss_bytes: bucket.max_rss_bytes,
                    max_process_count: bucket.max_process_count,
                })
                .collect(),
            top_processes,
            error: EffectOption(self.error().map(|message| {
                ServerProcessResourceHistoryResultError {
                    failure_tag:
                        ServerProcessResourceHistoryFailureTag::ProcessDiagnosticsQueryFailedError,
                    message,
                }
            })),
            incremental: history.incremental,
        }
    }

    /// Reads again after a failure (`server.retryResourceTelemetry`). There is no monitor process to
    /// restart, so `accepted` says whether the reading worked.
    pub async fn retry(&self) -> ResourceTelemetryRetryResult {
        let (snapshot, accepted) = self.refresh().await;
        ResourceTelemetryRetryResult {
            accepted,
            snapshot: ResourceTelemetrySnapshot::clone(&snapshot),
        }
    }

    fn error(&self) -> Option<String> {
        lock(&self.shared.state).error.clone()
    }

    fn interval_ms(&self) -> u64 {
        if self.shared.live.is_watched() {
            INTERVAL.as_millis() as u64
        } else {
            0
        }
    }

    /// A new snapshot, or after a failure the last one and `false`.
    async fn refresh(&self) -> (Arc<ResourceTelemetrySnapshot>, bool) {
        let is_recent = lock(&self.shared.state)
            .read_at_ms
            .is_some_and(|at| now_ms().abs_diff(at) <= MAX_GAP_MS);
        if !is_recent {
            self.read().await;
            tokio::time::sleep(PAIR_GAP).await;
        }
        let is_fresh = self.read().await;
        let latest = lock(&self.shared.state).latest.clone();
        (
            latest.unwrap_or_else(|| Arc::new(self.empty_snapshot())),
            is_fresh,
        )
    }

    async fn read(&self) -> bool {
        let this = self.clone();
        tokio::task::spawn_blocking(move || this.read_blocking())
            .await
            .unwrap_or(false)
    }

    fn read_blocking(&self) -> bool {
        let shared = &self.shared;
        let _reading = lock(&shared.reading);
        let started = Instant::now();
        let known = |identity| {
            let state = lock(&shared.state);
            state
                .known
                .get(&identity)
                .map(|known| (known.name.clone(), known.label.clone()))
        };
        let collected = collect::collect(shared.root, &known);
        let interval_ms = self.interval_ms();
        let mut state = lock(&shared.state);
        match collected {
            Ok(collected) => {
                state.cost = started.elapsed();
                state.record(collected, now_ms(), shared.root, interval_ms);
                true
            }
            Err(error) => {
                state.error = Some(format!("Could not read the processes: {error}"));
                if let Some(latest) = &state.latest {
                    let mut latest = ResourceTelemetrySnapshot::clone(latest);
                    latest.health = state.health();
                    state.latest = Some(Arc::new(latest));
                }
                false
            }
        }
    }

    fn empty_snapshot(&self) -> ResourceTelemetrySnapshot {
        let health = lock(&self.shared.state).health();
        snapshot(
            now_ms(),
            self.interval_ms(),
            Vec::new(),
            &Counters::default(),
            health,
        )
    }
}

/// What was added to a counter since the last reading.
fn added(now: u64, before: u64, elapsed_ms: u64) -> u64 {
    if elapsed_ms == 0 || elapsed_ms > MAX_GAP_MS {
        return 0;
    }
    now.saturating_sub(before)
}

fn per_second(bytes: u64, elapsed_ms: u64) -> f64 {
    bytes as f64 * 1_000.0 / elapsed_ms.max(1) as f64
}

impl State {
    fn health(&self) -> ResourceTelemetryHealth {
        health(
            self.read_at_ms,
            self.error.clone(),
            self.cost.as_micros() as u64,
            &self.counts,
        )
    }

    fn record(&mut self, collected: Collected, at_ms: u64, root: u32, interval_ms: u64) {
        let elapsed_ms = self
            .read_at_ms
            .map_or(0, |before| at_ms.saturating_sub(before));
        self.error = None;
        self.read_at_ms = Some(at_ms);
        self.counts = Counts {
            scanned: collected.scanned,
            retained: collected.readings.len(),
            inaccessible: collected.inaccessible,
        };
        let mut before = std::mem::take(&mut self.known);
        let mut rows = Vec::with_capacity(collected.readings.len());
        let mut processes = Vec::with_capacity(collected.readings.len());
        for (reading, depth, child_pids) in in_tree_order(collected.readings) {
            let known = before.remove(&reading.identity);
            let since = |now: u64, value: fn(&Known) -> u64| {
                known
                    .as_ref()
                    .map_or(0, |known| added(now, value(known), elapsed_ms))
            };
            let cpu_ms = since(reading.cpu_ms, |known| known.cpu_ms);
            let read_bytes = since(reading.read_bytes, |known| known.read_bytes);
            let written_bytes = since(reading.written_bytes, |known| known.written_bytes);
            let cpu_percent = per_second(cpu_ms, elapsed_ms) / 10.0;
            let first_seen_ms = known.as_ref().map_or(at_ms, |known| known.first_seen_ms);
            let peak_resident_bytes = known
                .as_ref()
                .map_or(0, |known| known.peak_resident_bytes)
                .max(reading.resident_bytes);
            self.counters.starts += u64::from(known.is_none());
            self.counters.cpu_ms += cpu_ms;
            self.counters.read_bytes += read_bytes;
            self.counters.written_bytes += written_bytes;
            rows.push(Row {
                identity: reading.identity,
                ppid: reading.ppid,
                depth,
                name: reading.name.clone(),
                label: reading.label.clone(),
                first_seen_ms,
                cpu_percent,
                resident_bytes: reading.resident_bytes,
                cpu_ms,
                read_bytes,
                written_bytes,
            });
            processes.push(ResourceTelemetryProcess {
                identity: ResourceTelemetryProcessIdentity {
                    pid: reading.identity.pid.into(),
                    start_time_ms: reading.identity.start_ms,
                },
                ppid: reading.ppid.into(),
                child_pids,
                depth: depth.into(),
                name: reading.name.to_string(),
                command: reading.label.to_string(),
                status: reading.status.to_owned(),
                category: if reading.identity.pid == root {
                    ResourceTelemetryProcessCategory::Server
                } else {
                    ResourceTelemetryProcessCategory::ServerChild
                },
                electron_type: None,
                electron_service_name: None,
                cpu_percent,
                cpu_time_ms: reading.cpu_ms,
                resident_bytes: reading.resident_bytes,
                peak_resident_bytes,
                virtual_bytes: reading.virtual_bytes,
                io_read_bytes: reading.read_bytes,
                io_write_bytes: reading.written_bytes,
                io_read_bytes_per_second: per_second(read_bytes, elapsed_ms),
                io_write_bytes_per_second: per_second(written_bytes, elapsed_ms),
                io_semantics: IO_SEMANTICS,
                idle_wakeups_per_second: None,
                run_time_ms: at_ms.saturating_sub(reading.identity.start_ms),
                first_seen_at: date(first_seen_ms),
                last_seen_at: date(at_ms),
            });
            self.known.insert(
                reading.identity,
                Known {
                    name: reading.name,
                    label: reading.label,
                    cpu_ms: reading.cpu_ms,
                    read_bytes: reading.read_bytes,
                    written_bytes: reading.written_bytes,
                    peak_resident_bytes,
                    first_seen_ms,
                },
            );
        }
        self.counters.exits += before.len() as u64;
        self.history.push(at_ms, rows);
        let health = self.health();
        self.latest = Some(Arc::new(snapshot(
            at_ms,
            interval_ms,
            processes,
            &self.counters,
            health,
        )));
    }
}

/// Parents before their children and siblings by id, each with its depth and children. The first
/// reading is the root.
fn in_tree_order(readings: Vec<Reading>) -> Vec<(Reading, u32, Vec<u64>)> {
    let mut children: HashMap<u32, Vec<Reading>> = HashMap::new();
    let mut readings = readings.into_iter();
    let mut stack: Vec<(Reading, u32)> =
        readings.next().map(|root| (root, 0)).into_iter().collect();
    for reading in readings {
        children.entry(reading.ppid).or_default().push(reading);
    }
    let mut ordered = Vec::new();
    while let Some((reading, depth)) = stack.pop() {
        let mut below = children.remove(&reading.identity.pid).unwrap_or_default();
        below.sort_by_key(|child| std::cmp::Reverse(child.identity.pid));
        let pids = below
            .iter()
            .rev()
            .map(|child| child.identity.pid.into())
            .collect();
        stack.extend(below.into_iter().map(|child| (child, depth + 1)));
        ordered.push((reading, depth, pids));
    }
    ordered
}

fn snapshot(
    at_ms: u64,
    interval_ms: u64,
    processes: Vec<ResourceTelemetryProcess>,
    counters: &Counters,
    health: ResourceTelemetryHealth,
) -> ResourceTelemetrySnapshot {
    let read_at = date(at_ms);
    let all = ResourceTelemetryAggregate {
        process_count: processes.len() as u64,
        current_cpu_percent: processes.iter().map(|p| p.cpu_percent).sum(),
        cpu_time_ms: counters.cpu_ms,
        current_rss_bytes: processes.iter().map(|p| p.resident_bytes).sum(),
        peak_rss_bytes: processes.iter().map(|p| p.peak_resident_bytes).sum(),
        io_read_bytes: counters.read_bytes,
        io_write_bytes: counters.written_bytes,
        io_read_bytes_per_second: processes.iter().map(|p| p.io_read_bytes_per_second).sum(),
        io_write_bytes_per_second: processes.iter().map(|p| p.io_write_bytes_per_second).sum(),
        process_starts: counters.starts,
        process_exits: counters.exits,
    };
    let none = ResourceTelemetryAggregate {
        process_count: 0,
        current_cpu_percent: 0.0,
        cpu_time_ms: 0,
        current_rss_bytes: 0,
        peak_rss_bytes: 0,
        io_read_bytes: 0,
        io_write_bytes: 0,
        io_read_bytes_per_second: 0.0,
        io_write_bytes_per_second: 0.0,
        process_starts: 0,
        process_exits: 0,
    };
    ResourceTelemetrySnapshot {
        read_at,
        sample_interval_ms: interval_ms,
        processes,
        groups: ResourceTelemetryGroups {
            backend: all.clone(),
            electron: none.clone(),
            monitor: none,
            all_vanish: all,
        },
        power: HostPowerSnapshot {
            source: HostPowerSource::Unknown,
            idle: BackgroundBooleanState::Unknown,
            idle_seconds: None,
            locked: BackgroundBooleanState::Unknown,
            suspended: false,
            on_battery: BackgroundBooleanState::Unknown,
            low_power_mode: BackgroundBooleanState::Unknown,
            thermal_state: HostPowerThermalState::Unknown,
            stale: true,
            updated_at: read_at,
        },
        speed_limit_percent: EffectOption(None),
        attribution: ResourceAttributionSnapshot {
            read_at,
            entries: Vec::new(),
        },
        health,
    }
}

fn health(
    read_at_ms: Option<u64>,
    error: Option<String>,
    cost_micros: u64,
    counts: &Counts,
) -> ResourceTelemetryHealth {
    ResourceTelemetryHealth {
        native: ResourceTelemetrySourceHealth {
            status: match (&error, read_at_ms) {
                (Some(_), _) => ResourceTelemetrySourceStatus::Degraded,
                (None, Some(_)) => ResourceTelemetrySourceStatus::Healthy,
                (None, None) => ResourceTelemetrySourceStatus::Starting,
            },
            last_sample_at: EffectOption(read_at_ms.map(date)),
            last_error: EffectOption(error),
        },
        desktop: ResourceTelemetrySourceHealth {
            status: ResourceTelemetrySourceStatus::Unavailable,
            last_sample_at: EffectOption(None),
            last_error: EffectOption(None),
        },
        sidecar_version: EffectOption(None),
        sidecar_pid: EffectOption(None),
        restart_count: 0,
        collection_duration_micros: cost_micros,
        scanned_process_count: counts.scanned as u64,
        retained_process_count: counts.retained as u64,
        inaccessible_process_count: counts.inaccessible as u64,
    }
}

fn display_name(name: &str) -> String {
    if name.is_empty() { "unknown" } else { name }.to_owned()
}

fn elapsed(run_time_ms: u64) -> String {
    let seconds = run_time_ms / 1_000;
    let (hours, minutes, seconds) = (seconds / 3_600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(pid: u32, start_ms: u64, ppid: u32, cpu_ms: u64) -> Reading {
        Reading {
            identity: Identity { pid, start_ms },
            ppid,
            name: "node".into(),
            label: "node".into(),
            status: "Runnable",
            cpu_ms,
            resident_bytes: 10,
            virtual_bytes: 10,
            read_bytes: 0,
            written_bytes: 0,
        }
    }

    fn collected(readings: Vec<Reading>) -> Collected {
        Collected {
            readings,
            ..Collected::default()
        }
    }

    #[test]
    fn a_share_needs_two_readings_of_the_same_process() {
        let mut state = State::default();
        let mut cpu = |at_ms, readings| -> Vec<(u64, f64)> {
            state.record(collected(readings), at_ms, 1, 1_000);
            let latest = state.latest.clone().unwrap();
            latest
                .processes
                .iter()
                .map(|p| (p.identity.pid, p.cpu_percent))
                .collect()
        };
        assert_eq!(
            cpu(1_000, vec![reading(1, 0, 0, 500), reading(7, 0, 1, 900)]),
            [(1, 0.0), (7, 0.0)]
        );
        assert_eq!(
            cpu(2_000, vec![reading(1, 0, 0, 750), reading(7, 0, 1, 2_900)]),
            [(1, 25.0), (7, 200.0)]
        );
        // The id 7 belongs to a new process, and the counter of 1 fell.
        assert_eq!(
            cpu(3_000, vec![reading(1, 0, 0, 100), reading(7, 5, 1, 4_000)]),
            [(1, 0.0), (7, 0.0)]
        );
        // The computer slept.
        assert_eq!(cpu(90_000, vec![reading(1, 0, 0, 50_000)]), [(1, 0.0)]);
        let counters = &state.counters;
        assert_eq!(
            (counters.cpu_ms, counters.starts, counters.exits),
            (2_250, 3, 2)
        );
    }

    #[test]
    fn the_tree_lists_parents_first() {
        let readings = [(1, 0), (9, 1), (4, 1), (5, 9), (6, 4)];
        let readings = readings
            .map(|(pid, ppid)| reading(pid, 0, ppid, 0))
            .to_vec();
        let order: Vec<_> = in_tree_order(readings)
            .into_iter()
            .map(|(r, depth, _)| (r.identity.pid, depth))
            .collect();
        assert_eq!(order, [(1, 0), (4, 1), (6, 2), (9, 1), (5, 2)]);
    }

    fn sleeper() -> std::process::Child {
        let mut command = if cfg!(windows) {
            let mut command = std::process::Command::new("ping");
            command.args(["-n", "60", "127.0.0.1"]);
            command
        } else {
            let mut command = std::process::Command::new("sleep");
            command.arg("60");
            command
        };
        command.stdout(std::process::Stdio::null()).spawn().unwrap()
    }

    #[tokio::test]
    async fn only_the_selected_process_below_this_server_can_be_ended() {
        let processes = Processes::new();
        let mut child = sleeper();
        let listed = processes.diagnostics().await;
        let entry = listed
            .processes
            .iter()
            .find(|p| p.pid == u64::from(child.id()))
            .unwrap();
        let input = |pid: u64, start_time_ms: u64| ServerSignalProcessInput {
            pid,
            start_time_ms,
            signal: ServerProcessSignal::Sigkill,
        };

        let server = processes.signal(input(std::process::id().into(), 0)).await;
        assert_eq!(
            server.message.0.unwrap(),
            "Refusing to signal the Vanish server process."
        );
        let reused = processes
            .signal(input(entry.pid, entry.start_time_ms + 1))
            .await;
        assert!(!reused.signaled && reused.message.0.unwrap().contains("no longer matches"));
        // Another tree sees the same process as a stranger.
        let other = Processes::below(child.id());
        let mut stranger = sleeper();
        let start_ms = processes.diagnostics().await;
        let start_ms = start_ms
            .processes
            .iter()
            .find(|p| p.pid == u64::from(stranger.id()))
            .unwrap();
        let foreign = other
            .signal(input(stranger.id().into(), start_ms.start_time_ms))
            .await;
        assert!(!foreign.signaled && stranger.try_wait().unwrap().is_none());
        assert!(child.try_wait().unwrap().is_none());

        let ended = processes
            .signal(input(entry.pid, entry.start_time_ms))
            .await;
        assert!(ended.signaled, "{:?}", ended.message);
        assert!(!child.wait().unwrap().success());
        stranger.kill().unwrap();
        stranger.wait().unwrap();
    }

    #[tokio::test]
    async fn nothing_is_read_after_the_last_watcher_left() {
        let processes = Processes::new();
        let samples = |processes: &Processes| {
            let input = ResourceTelemetryHistoryInput {
                window_ms: 60_000,
                bucket_ms: 60_000,
                since_timestamp: None,
            };
            processes
                .history(&input)
                .top_processes
                .first()
                .map_or(0, |p| p.sample_count)
        };
        let mut first = processes.watch();
        assert_eq!(first.next().await.unwrap().sample_interval_ms, 1_000);
        let mut second = processes.watch();
        second.next().await.unwrap();
        drop(first);
        second.next().await.unwrap();
        drop(second);
        tokio::time::sleep(Duration::from_millis(300)).await;
        let before = samples(&processes);
        assert!(before >= 3);
        tokio::time::sleep(Duration::from_millis(1_500)).await;
        assert_eq!(samples(&processes), before);
    }
}
