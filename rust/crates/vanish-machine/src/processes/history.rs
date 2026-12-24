//! The last hour of readings and the charts made from it.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use vanish_contracts::{
    ResourceTelemetryHealth, ResourceTelemetryHistory, ResourceTelemetryHistoryBucket,
    ResourceTelemetryHistoryInput, ResourceTelemetryIoSemantics, ResourceTelemetryProcessCategory,
    ResourceTelemetryProcessIdentity, ResourceTelemetryProcessSummary,
};

use super::collect::Identity;
use crate::time::date;

const RETENTION_MS: u64 = 60 * 60_000;
const MAX_SAMPLES: usize = 3_600;
const MAX_ROWS: usize = 20_000;

/// One process in one sample. The counters hold what was added since the sample before.
#[derive(Debug, Clone)]
pub(crate) struct Row {
    pub(crate) identity: Identity,
    pub(crate) ppid: u32,
    pub(crate) depth: u32,
    pub(crate) name: Arc<str>,
    pub(crate) label: Arc<str>,
    pub(crate) first_seen_ms: u64,
    pub(crate) cpu_percent: f64,
    pub(crate) resident_bytes: u64,
    pub(crate) cpu_ms: u64,
    pub(crate) read_bytes: u64,
    pub(crate) written_bytes: u64,
}

struct Sample {
    at_ms: u64,
    sequence: u64,
    rows: Vec<Row>,
}

#[derive(Default)]
pub(crate) struct History {
    samples: VecDeque<Sample>,
    rows: usize,
    sequence: u64,
}

/// What does not come from the samples.
pub(crate) struct Context {
    pub(crate) now_ms: u64,
    pub(crate) server_pid: u32,
    pub(crate) sample_interval_ms: u64,
    pub(crate) io_semantics: ResourceTelemetryIoSemantics,
    pub(crate) health: ResourceTelemetryHealth,
}

struct Totals {
    at_ms: u64,
    cpu_percent: f64,
    resident_bytes: u64,
    processes: u64,
    read_bytes: u64,
    written_bytes: u64,
}

struct Summary<'a> {
    latest: &'a Row,
    last_seen_ms: u64,
    cpu_percent_total: f64,
    max_cpu_percent: f64,
    cpu_ms: u64,
    peak_resident_bytes: u64,
    read_bytes: u64,
    written_bytes: u64,
    samples: u64,
}

impl History {
    pub(crate) fn push(&mut self, at_ms: u64, rows: Vec<Row>) {
        // The clock was set back: what lies in the future now never leaves the window.
        while self
            .samples
            .back()
            .is_some_and(|sample| sample.at_ms > at_ms)
        {
            self.rows -= self
                .samples
                .pop_back()
                .map_or(0, |sample| sample.rows.len());
        }
        self.sequence += 1;
        self.rows += rows.len();
        self.samples.push_back(Sample {
            at_ms,
            sequence: self.sequence,
            rows,
        });
        while self.samples.len() > 1
            && (self.samples.len() > MAX_SAMPLES
                || self.rows > MAX_ROWS
                || self
                    .samples
                    .front()
                    .is_some_and(|s| s.at_ms + RETENTION_MS < at_ms))
        {
            self.rows -= self
                .samples
                .pop_front()
                .map_or(0, |sample| sample.rows.len());
        }
    }

    pub(crate) fn read(
        &self,
        input: &ResourceTelemetryHistoryInput,
        context: Context,
    ) -> ResourceTelemetryHistory {
        let now_ms = context.now_ms;
        let window_ms = input.window_ms.clamp(1_000, RETENTION_MS);
        let bucket_ms = input.bucket_ms.clamp(1_000, window_ms);
        let slot = |ms: u64| ms / bucket_ms * bucket_ms;
        let window_start = now_ms.saturating_sub(window_ms);
        let end = self
            .samples
            .partition_point(|sample| sample.at_ms <= now_ms);
        let start = self
            .samples
            .partition_point(|sample| sample.at_ms < window_start)
            .min(end);
        let before = start
            .checked_sub(1)
            .and_then(|index| self.samples.get(index));

        let mut totals = Vec::with_capacity(end - start);
        let mut summaries: HashMap<Identity, Summary> = HashMap::new();
        let mut recomputed = HashSet::from([slot(window_start)]);
        let mut row_count = 0;
        for (index, sample) in self.samples.range(start..end).enumerate() {
            // The first sample also counts what happened before the window began.
            let share = match before {
                Some(before) if index == 0 && sample.at_ms > before.at_ms => {
                    (sample.at_ms - window_start) as f64 / (sample.at_ms - before.at_ms) as f64
                }
                _ => 1.0,
            };
            if share < 1.0 {
                recomputed.insert(slot(sample.at_ms));
            }
            let scaled = |value: u64| {
                if share < 1.0 {
                    (value as f64 * share).round() as u64
                } else {
                    value
                }
            };
            let mut total = Totals {
                at_ms: sample.at_ms,
                cpu_percent: 0.0,
                resident_bytes: 0,
                processes: sample.rows.len() as u64,
                read_bytes: 0,
                written_bytes: 0,
            };
            row_count += total.processes;
            for row in &sample.rows {
                let (cpu, read, written) = (
                    scaled(row.cpu_ms),
                    scaled(row.read_bytes),
                    scaled(row.written_bytes),
                );
                total.cpu_percent += row.cpu_percent;
                total.resident_bytes += row.resident_bytes;
                total.read_bytes += read;
                total.written_bytes += written;
                let summary = summaries.entry(row.identity).or_insert_with(|| Summary {
                    latest: row,
                    last_seen_ms: 0,
                    cpu_percent_total: 0.0,
                    max_cpu_percent: 0.0,
                    cpu_ms: 0,
                    peak_resident_bytes: 0,
                    read_bytes: 0,
                    written_bytes: 0,
                    samples: 0,
                });
                summary.latest = row;
                summary.last_seen_ms = sample.at_ms;
                summary.cpu_percent_total += row.cpu_percent;
                summary.max_cpu_percent = summary.max_cpu_percent.max(row.cpu_percent);
                summary.cpu_ms += cpu;
                summary.peak_resident_bytes = summary.peak_resident_bytes.max(row.resident_bytes);
                summary.read_bytes += read;
                summary.written_bytes += written;
                summary.samples += 1;
            }
            totals.push(total);
        }

        let mut buckets = buckets(&totals, window_start, now_ms, bucket_ms);
        let mut incremental = None;
        let in_window: Vec<u64> = self.samples.range(start..end).map(|s| s.sequence).collect();
        let is_unbroken = !in_window.is_empty() && in_window.windows(2).all(|s| s[0] + 1 == s[1]);
        let since = input
            .since_timestamp
            .filter(|since| (window_start..=now_ms).contains(since));
        if let (Some(since), true) = (since, is_unbroken) {
            let all = buckets.len();
            let first = totals
                .first()
                .filter(|_| before.is_none())
                .map(|t| slot(t.at_ms));
            let last = totals.last().map(|t| slot(t.at_ms));
            buckets.retain(|bucket| {
                let at = u64::try_from(bucket.started_at.epoch_millis()).unwrap_or(0);
                first.is_some_and(|first| slot(at) <= first)
                    || last.is_some_and(|last| slot(at) >= last)
                    || recomputed.contains(&slot(at))
                    || at >= window_start.max(slot(since))
            });
            incremental = (buckets.len() < all).then_some(true);
        }

        ResourceTelemetryHistory {
            read_at: date(now_ms),
            window_ms,
            bucket_ms,
            sample_interval_ms: context.sample_interval_ms,
            retained_sample_count: totals.len() as u64 + row_count,
            buckets,
            top_processes: top_processes(summaries, &context),
            health: context.health,
            incremental,
        }
    }
}

fn buckets(
    totals: &[Totals],
    window_start: u64,
    now_ms: u64,
    bucket_ms: u64,
) -> Vec<ResourceTelemetryHistoryBucket> {
    let mut buckets = Vec::new();
    let mut rest = totals;
    let mut started = window_start;
    while started < now_ms {
        let ended = (started / bucket_ms * bucket_ms + bucket_ms).min(now_ms);
        let is_last = ended == now_ms;
        let count = rest.partition_point(|t| t.at_ms < ended || is_last && t.at_ms == ended);
        let (inside, after) = rest.split_at(count);
        rest = after;
        let highest = |value: fn(&Totals) -> u64| inside.iter().map(value).max().unwrap_or(0);
        let cpu: f64 = inside.iter().map(|t| t.cpu_percent).sum();
        buckets.push(ResourceTelemetryHistoryBucket {
            started_at: date(started),
            ended_at: date(ended),
            avg_cpu_percent: cpu / (count.max(1) as f64),
            max_cpu_percent: inside.iter().map(|t| t.cpu_percent).fold(0.0, f64::max),
            max_rss_bytes: highest(|t| t.resident_bytes),
            io_read_bytes: inside.iter().map(|t| t.read_bytes).sum(),
            io_write_bytes: inside.iter().map(|t| t.written_bytes).sum(),
            max_process_count: highest(|t| t.processes),
        });
        started = ended;
    }
    buckets
}

fn top_processes(
    summaries: HashMap<Identity, Summary>,
    context: &Context,
) -> Vec<ResourceTelemetryProcessSummary> {
    let mut summaries: Vec<Summary> = summaries.into_values().collect();
    summaries.sort_by(|a, b| {
        let key = |s: &Summary| (s.cpu_ms, s.peak_resident_bytes);
        key(b)
            .cmp(&key(a))
            .then(a.latest.identity.pid.cmp(&b.latest.identity.pid))
    });
    let to_contract = |summary: Summary| {
        let row = summary.latest;
        ResourceTelemetryProcessSummary {
            identity: ResourceTelemetryProcessIdentity {
                pid: row.identity.pid.into(),
                start_time_ms: row.identity.start_ms,
            },
            ppid: row.ppid.into(),
            depth: row.depth.into(),
            name: row.name.to_string(),
            command: row.label.to_string(),
            category: if row.identity.pid == context.server_pid {
                ResourceTelemetryProcessCategory::Server
            } else {
                ResourceTelemetryProcessCategory::ServerChild
            },
            first_seen_at: date(row.first_seen_ms),
            last_seen_at: date(summary.last_seen_ms),
            current_cpu_percent: row.cpu_percent,
            avg_cpu_percent: summary.cpu_percent_total / summary.samples as f64,
            max_cpu_percent: summary.max_cpu_percent,
            cpu_time_ms: summary.cpu_ms,
            current_rss_bytes: row.resident_bytes,
            peak_rss_bytes: summary.peak_resident_bytes,
            io_read_bytes: summary.read_bytes,
            io_write_bytes: summary.written_bytes,
            io_semantics: context.io_semantics,
            sample_count: summary.samples,
        }
    };
    summaries.into_iter().map(to_contract).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(pid: u32, cpu_percent: f64, cpu_ms: u64) -> Row {
        Row {
            identity: Identity { pid, start_ms: 1 },
            ppid: 1,
            depth: 1,
            name: "node".into(),
            label: "codex".into(),
            first_seen_ms: 0,
            cpu_percent,
            resident_bytes: u64::from(pid) * 100,
            cpu_ms,
            read_bytes: cpu_ms * 2,
            written_bytes: 0,
        }
    }

    fn read(
        history: &History,
        now_ms: u64,
        window: u64,
        bucket: u64,
        since: Option<u64>,
    ) -> ResourceTelemetryHistory {
        let input = ResourceTelemetryHistoryInput {
            window_ms: window,
            bucket_ms: bucket,
            since_timestamp: since,
        };
        history.read(
            &input,
            Context {
                now_ms,
                server_pid: 1,
                sample_interval_ms: 1_000,
                io_semantics: ResourceTelemetryIoSemantics::AllIo,
                health: super::super::health(None, None, 0, &Default::default()),
            },
        )
    }

    #[test]
    fn samples_fall_into_buckets_on_the_clock_and_the_first_one_counts_in_part() {
        let mut history = History::default();
        for at in [9_000, 11_000, 14_999, 15_000, 20_000] {
            history.push(at, vec![row(1, 10.0, 1_000), row(2, 30.0, 100)]);
        }
        // The window begins at 10 000, halfway between the first two samples.
        let result = read(&history, 20_000, 10_000, 5_000, None);
        let bounds: Vec<_> = result
            .buckets
            .iter()
            .map(|b| {
                (
                    b.started_at.epoch_millis(),
                    b.ended_at.epoch_millis(),
                    b.io_read_bytes,
                )
            })
            .collect();
        assert_eq!(
            bounds,
            [(10_000, 15_000, 1_100 + 2_200), (15_000, 20_000, 4_400)]
        );
        assert_eq!(result.buckets[0].avg_cpu_percent, 40.0);
        assert_eq!(result.buckets[1].max_rss_bytes, 300);
        assert_eq!(result.retained_sample_count, 4 + 8);
        assert_eq!(result.top_processes[0].cpu_time_ms, 500 + 3_000);
        assert_eq!(result.top_processes[0].sample_count, 4);
    }

    #[test]
    fn a_follow_up_returns_only_what_may_have_changed() {
        let mut history = History::default();
        for second in 0..=60 {
            history.push(second * 1_000, vec![row(1, 1.0, 1)]);
        }
        let starts = |result: &ResourceTelemetryHistory| -> Vec<i64> {
            result
                .buckets
                .iter()
                .map(|b| b.started_at.epoch_millis() / 1_000)
                .collect()
        };
        let follow_up = read(&history, 60_500, 40_000, 10_000, Some(50_000));
        assert_eq!(follow_up.incremental, Some(true));
        // The bucket the window cuts, and those from the last read on.
        assert_eq!(starts(&follow_up), [20, 50, 60]);
        assert_eq!(
            read(&history, 60_500, 40_000, 10_000, Some(1_000)).incremental,
            None
        );

        // After the clock was set back, nothing kept earlier can be trusted.
        history.push(55_000, vec![row(1, 1.0, 1)]);
        assert_eq!(
            read(&history, 60_500, 40_000, 10_000, Some(50_000)).incremental,
            None
        );
    }
}
