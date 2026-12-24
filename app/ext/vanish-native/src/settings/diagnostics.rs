//! What a server does now, what it used, what its logs tell, and where it sends its telemetry. The
//! words and rules are in `vanish_client::settings::diagnostics`.

use std::sync::Arc;

use nsh_core::prelude::*;
use vanish_client::contracts::{
    Empty, ObservabilitySettings, OtlpEndpointCheckInput, OtlpSignal, ResourceTelemetryHistory,
    ResourceTelemetrySnapshot, ServerConfig, ServerTraceDiagnosticsResult,
    ServerUpdateSettingsInput, methods,
};
use vanish_client::settings::diagnostics;
use vanish_client::{FeedEvent, ServerKey, ServerSnapshot};

use super::area::{self, Area, At};
use crate::live;

/// A process of the server, or the server itself.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ProcessRow {
    /// Names this process, and no later one that gets its id.
    pub key: String,
    /// Its process id.
    pub pid: f64,
    /// How many processes are between it and the server; 0 is the server.
    pub depth: f64,
    /// The program's name.
    pub name: String,
    /// What the server says it runs. Arguments are left out: they may hold secrets.
    pub command: String,
    /// What it belongs to, such as "Agent" or "Below a terminal".
    pub kind: String,
    /// The share of one processor in percent.
    pub cpu: f64,
    /// Bytes in memory.
    pub memory: f64,
    /// Bytes read per second.
    pub read: f64,
    /// Bytes written per second.
    pub write: f64,
    /// Processor time since it started.
    pub cpu_seconds: f64,
    /// It started others; they follow it in the list.
    pub children: bool,
    /// The server lets it be stopped.
    pub can_stop: bool,
}

/// What the server and everything it started use now.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ProcessView {
    /// The shares of all processes together, in percent of one processor.
    pub cpu: f64,
    /// Bytes in memory.
    pub memory: f64,
    /// Bytes read per second.
    pub read: f64,
    /// Bytes written per second.
    pub write: f64,
    /// The process id of the server.
    pub server_pid: f64,
    /// When it was measured, in epoch milliseconds.
    pub at: f64,
    /// Why the numbers are old or missing.
    pub error: Option<String>,
    /// Parents before their children.
    pub rows: Vec<ProcessRow>,
}

impl From<&ResourceTelemetrySnapshot> for ProcessView {
    fn from(snapshot: &ResourceTelemetrySnapshot) -> Self {
        let all = &snapshot.groups.all_t3;
        let rows = diagnostics::running(snapshot)
            .into_iter()
            .zip(&snapshot.processes)
            .map(|(shown, process)| ProcessRow {
                key: shown.key,
                pid: shown.pid as f64,
                depth: process.depth as f64,
                name: shown.name,
                command: shown.command,
                kind: shown.kind.to_owned(),
                cpu: process.cpu_percent,
                memory: process.resident_bytes as f64,
                read: process.io_read_bytes_per_second,
                write: process.io_write_bytes_per_second,
                cpu_seconds: process.cpu_time_ms as f64 / 1_000.0,
                children: !process.child_pids.is_empty(),
                can_stop: diagnostics::can_stop(process.category),
            })
            .collect();
        Self {
            cpu: all.current_cpu_percent,
            memory: all.current_rss_bytes as f64,
            read: all.io_read_bytes_per_second,
            write: all.io_write_bytes_per_second,
            server_pid: diagnostics::server_pid(snapshot) as f64,
            at: snapshot.read_at.epoch_millis() as f64,
            error: diagnostics::failure(&snapshot.health),
            rows,
        }
    }
}

/// What all processes used in one part of a period.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct UseBucket {
    /// When the part began, in epoch milliseconds.
    pub at: f64,
    /// The share of one processor in percent, on average.
    pub cpu: f64,
    /// The highest share.
    pub peak: f64,
    /// The most bytes in memory.
    pub memory: f64,
    /// Bytes read.
    pub read: f64,
    /// Bytes written.
    pub write: f64,
}

/// What one process used in a period.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct UseRow {
    /// Names this process, and no later one that gets its id.
    pub key: String,
    /// Its process id.
    pub pid: f64,
    /// The program's name.
    pub name: String,
    /// What the server says it runs, without arguments.
    pub command: String,
    /// What it belongs to, such as "Agent" or "Below a terminal".
    pub kind: String,
    /// Processor time.
    pub cpu_seconds: f64,
    /// The highest share of one processor in percent.
    pub peak_cpu: f64,
    /// The most bytes in memory.
    pub peak_memory: f64,
    /// Bytes read.
    pub read: f64,
    /// Bytes written.
    pub write: f64,
}

/// What a server's processes used in the last minutes.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct UseHistory {
    /// When it was put together, in epoch milliseconds.
    pub at: f64,
    /// Why the newest part may be missing.
    pub error: Option<String>,
    /// The parts of the period, oldest first; none when nothing was measured.
    pub buckets: Vec<UseBucket>,
    /// The processes, the one with the most processor time first.
    pub rows: Vec<UseRow>,
}

impl From<&ResourceTelemetryHistory> for UseHistory {
    fn from(history: &ResourceTelemetryHistory) -> Self {
        let buckets = diagnostics::bars(history)
            .iter()
            .map(|bucket| UseBucket {
                at: bucket.started_at.epoch_millis() as f64,
                cpu: bucket.avg_cpu_percent,
                peak: bucket.max_cpu_percent,
                memory: bucket.max_rss_bytes as f64,
                read: bucket.io_read_bytes as f64,
                write: bucket.io_write_bytes as f64,
            })
            .collect();
        let rows = diagnostics::measured(history)
            .into_iter()
            .zip(&history.top_processes)
            .map(|(shown, process)| UseRow {
                key: shown.key,
                pid: shown.pid as f64,
                name: shown.name,
                command: shown.command,
                kind: shown.kind.to_owned(),
                cpu_seconds: process.cpu_time_ms as f64 / 1_000.0,
                peak_cpu: process.max_cpu_percent,
                peak_memory: process.peak_rss_bytes as f64,
                read: process.io_read_bytes as f64,
                write: process.io_write_bytes as f64,
            })
            .collect();
        Self {
            at: history.read_at.epoch_millis() as f64,
            error: diagnostics::failure(&history.health),
            buckets,
            rows,
        }
    }
}

/// A step of the server that failed.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct FailedSpan {
    /// The step.
    pub name: String,
    /// Why it failed.
    pub cause: String,
    /// How long it took, in milliseconds.
    pub ms: f64,
    /// When it ended, in epoch milliseconds.
    pub at: f64,
}

/// A failure that happened more than once.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct CommonFailure {
    /// The step.
    pub name: String,
    /// Why it failed.
    pub cause: String,
    /// How often.
    pub count: f64,
    /// When it last happened, in epoch milliseconds.
    pub at: f64,
}

/// A step that took long.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct SlowSpan {
    /// The step.
    pub name: String,
    /// How long it took, in milliseconds.
    pub ms: f64,
    /// When it ended, in epoch milliseconds.
    pub at: f64,
    /// Finds everything that belongs to it in the log files.
    pub trace: String,
}

/// A warning or an error the server wrote down.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct LogLine {
    /// "Warning", "Error" or "Fatal".
    pub level: String,
    /// The step it was written in.
    pub span: String,
    /// What it says.
    pub text: String,
    /// When, in epoch milliseconds.
    pub at: f64,
    /// Finds everything that belongs to it in the log files.
    pub trace: String,
}

/// How often a step was taken and how long it took.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct SpanCount {
    /// The step.
    pub name: String,
    /// How often it was taken.
    pub count: f64,
    /// How often it failed.
    pub failures: f64,
    /// Milliseconds on average.
    pub average: f64,
    /// Milliseconds the longest time.
    pub longest: f64,
}

/// What the logs of a server tell.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct LogReport {
    /// When they were read, in epoch milliseconds.
    pub at: f64,
    /// Steps in the logs.
    pub spans: f64,
    /// Steps that failed.
    pub failed: f64,
    /// Steps that took longer than `slow_from`.
    pub slow: f64,
    /// What counts as slow, in milliseconds.
    pub slow_from: f64,
    /// Lines that make no sense.
    pub unreadable: f64,
    /// Why the report is not complete.
    pub note: Option<String>,
    /// The newest failures.
    pub failures: Vec<FailedSpan>,
    /// The failures that happened more than once, the most frequent first.
    pub common: Vec<CommonFailure>,
    /// The steps that took longest.
    pub slowest: Vec<SlowSpan>,
    /// The newest warnings and errors.
    pub lines: Vec<LogLine>,
    /// The most frequent steps.
    pub names: Vec<SpanCount>,
}

impl From<ServerTraceDiagnosticsResult> for LogReport {
    fn from(report: ServerTraceDiagnosticsResult) -> Self {
        let note = diagnostics::log_note(&report);
        let failures = report.latest_failures.into_iter().map(|failure| FailedSpan {
            name: failure.name,
            cause: failure.cause,
            ms: failure.duration_ms,
            at: failure.ended_at.epoch_millis() as f64,
        });
        let common = report
            .common_failures
            .into_iter()
            .filter(|failure| failure.count > 1)
            .map(|failure| CommonFailure {
                name: failure.name,
                cause: failure.cause,
                count: failure.count as f64,
                at: failure.last_seen_at.epoch_millis() as f64,
            });
        let slowest = report.slowest_spans.into_iter().map(|span| SlowSpan {
            name: span.name,
            ms: span.duration_ms,
            at: span.ended_at.epoch_millis() as f64,
            trace: span.trace_id,
        });
        let lines = report
            .latest_warning_and_error_logs
            .into_iter()
            .map(|line| LogLine {
                level: diagnostics::level(&line.level),
                span: line.span_name,
                text: line.message,
                at: line.seen_at.epoch_millis() as f64,
                trace: line.trace_id,
            });
        let names = report.top_spans_by_count.into_iter().map(|span| SpanCount {
            name: span.name,
            count: span.count as f64,
            failures: span.failure_count as f64,
            average: span.average_duration_ms,
            longest: span.max_duration_ms,
        });
        Self {
            at: report.read_at.epoch_millis() as f64,
            spans: report.record_count as f64,
            failed: report.failure_count as f64,
            slow: report.slow_span_count as f64,
            slow_from: report.slow_span_threshold_ms as f64,
            unreadable: report.parse_error_count as f64,
            note,
            failures: failures.collect(),
            common: common.collect(),
            slowest: slowest.collect(),
            lines: lines.collect(),
            names: names.collect(),
        }
    }
}

/// A kind of telemetry.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PropEnum)]
pub enum ExportSignal {
    /// The steps the server takes.
    #[default]
    Traces,
    /// Its numbers.
    Metrics,
    /// What it writes down.
    Logs,
}

impl From<OtlpSignal> for ExportSignal {
    fn from(signal: OtlpSignal) -> Self {
        match signal {
            OtlpSignal::Traces => Self::Traces,
            OtlpSignal::Metrics => Self::Metrics,
            OtlpSignal::Logs => Self::Logs,
        }
    }
}

impl From<ExportSignal> for OtlpSignal {
    fn from(signal: ExportSignal) -> Self {
        match signal {
            ExportSignal::Traces => Self::Traces,
            ExportSignal::Metrics => Self::Metrics,
            ExportSignal::Logs => Self::Logs,
        }
    }
}

/// Where a server sends one kind of telemetry. An empty address sends nothing.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ExportAddress {
    /// Which kind.
    pub signal: ExportSignal,
    /// The address in the settings.
    pub saved: String,
    /// The address the server runs with.
    pub running: String,
    /// What the running address comes from when it goes before the saved one.
    pub fixed_by: Option<String>,
}

/// The addresses to save. An empty one sends nothing.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ExportAddresses {
    /// For the traces.
    pub traces: String,
    /// For the metrics.
    pub metrics: String,
    /// For the logs.
    pub logs: String,
}

/// What a test of an address came to.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ExportCheck {
    /// The collector took what was sent.
    pub ok: bool,
    /// What happened, in a few words.
    pub text: String,
}

thread_local! {
    static PROCESSES: Area<Option<ProcessView>, Option<ProcessView>> = Area::new(
        |_| false,
        |client, at| {
            vec![area::source::<methods::SubscribeResourceTelemetry, _>(
                client,
                &at.server,
                &Empty {},
                take,
            )]
        },
        |_, _, view| view.clone(),
    );
}

fn take(view: &mut Option<ProcessView>, event: FeedEvent<ResourceTelemetrySnapshot>) {
    match event {
        FeedEvent::Value(snapshot) => *view = Some(ProcessView::from(&snapshot)),
        // Each reading is whole, so the last one stays until the next.
        FeedEvent::Restarted => {}
        FeedEvent::Failed(error) => {
            view.get_or_insert_default().error = Some(error.to_string());
        }
    }
}

fn known(server: &ServerKey) -> Result<Arc<ServerSnapshot>, String> {
    live::client()
        .and_then(|client| client.server(server))
        .ok_or_else(|| "Not connected to a server.".to_owned())
}

fn config(server: &ServerKey) -> Result<Arc<ServerConfig>, String> {
    let known = known(server)?;
    known
        .config
        .clone()
        .ok_or_else(|| format!("{} has not said yet how it is set up.", known.label))
}

/// The saved addresses, asked from the server: right after they are saved, the client's own
/// settings may still be the old ones.
async fn saved(server: &ServerKey) -> Result<ObservabilitySettings, String> {
    let settings = live::command(|client| {
        client.call::<methods::ServerGetSettings>(server.clone(), &Empty {})
    })
    .await?;
    Ok(settings.observability)
}

/// What a server does, what it used, what went wrong, and where it reports to.
#[module]
pub struct ServerDiagnostics;

#[module]
impl ServerDiagnostics {
    /// The processes as last measured, or null when nobody listens or nothing came yet.
    pub fn now(server: String) -> Option<ProcessView> {
        area::now(&PROCESSES, &At::server(server))
    }

    /// Hears every later measurement. The server measures only while somebody listens.
    pub fn on_change(
        server: String,
        #[args(view)] listener: Callback<Option<ProcessView>>,
    ) -> Stop {
        area::on_change(&PROCESSES, At::server(server), listener)
    }

    /// Asks a process to end, or ends it at once with `force`. Gives a text when it had ended
    /// before.
    pub async fn stop(server: String, key: String, force: bool) -> Result<Option<String>, String> {
        let input = diagnostics::stop_input(&key, force)
            .ok_or_else(|| "There is no such process.".to_owned())?;
        let answer = live::command(|client| {
            client.call::<methods::ServerSignalProcess>(ServerKey::new(server), &input)
        })
        .await?;
        diagnostics::stopped(answer)
    }

    /// What the processes used in the last 5, 15, 30 or 60 minutes.
    pub async fn history(server: String, minutes: f64) -> Result<UseHistory, String> {
        let input = diagnostics::history_input(minutes);
        let history = live::command(|client| {
            client.call::<methods::ServerGetResourceTelemetryHistory>(
                ServerKey::new(server),
                &input,
            )
        })
        .await?;
        Ok(UseHistory::from(&history))
    }

    /// Reads the logs of the server and sums them up.
    pub async fn logs(server: String) -> Result<LogReport, String> {
        let report = live::command(|client| {
            client.call::<methods::ServerGetTraceDiagnostics>(ServerKey::new(server), &Empty {})
        })
        .await;
        report
            .map(LogReport::from)
            .map_err(diagnostics::logs_refusal)
    }

    /// Shows the folder of the logs in the file manager.
    pub async fn open_logs(server: String) -> Result<(), String> {
        let server = ServerKey::new(server);
        let input = diagnostics::open_logs_input(&known(&server)?)?;
        live::command(|client| client.call::<methods::ShellOpenInEditor>(server, &input)).await
    }

    /// Where the server sends its telemetry: what is saved and what it runs with.
    pub async fn exports(server: String) -> Result<Vec<ExportAddress>, String> {
        let server = ServerKey::new(server);
        let saved = saved(&server).await?;
        let config = config(&server)?;
        let exports = diagnostics::exports(&saved, &config.observability);
        Ok(exports
            .into_iter()
            .map(|export| ExportAddress {
                signal: export.signal.into(),
                saved: export.saved,
                running: export.running,
                fixed_by: export.fixed_by,
            })
            .collect())
    }

    /// Lets the server send something empty to an address to see whether it is taken.
    pub async fn check_export(
        server: String,
        signal: ExportSignal,
        address: String,
    ) -> Result<ExportCheck, String> {
        let server = ServerKey::new(server);
        let address = address.trim();
        diagnostics::can_check(&config(&server)?, address)?;
        let input = OtlpEndpointCheckInput {
            signal: signal.into(),
            url: address.to_owned(),
        };
        let result = live::command(|client| {
            client.call::<methods::ServerCheckOtlpEndpoint>(server, &input)
        })
        .await?;
        let (ok, text) = diagnostics::checked(&result);
        Ok(ExportCheck { ok, text })
    }

    /// Saves the addresses. The server uses them after its next start.
    pub async fn save_exports(server: String, addresses: ExportAddresses) -> Result<(), String> {
        let server = ServerKey::new(server);
        let wanted = ObservabilitySettings {
            otlp_traces_url: addresses.traces,
            otlp_metrics_url: addresses.metrics,
            otlp_logs_url: addresses.logs,
        };
        let Some(patch) = diagnostics::save_exports(&saved(&server).await?, &wanted)? else {
            return Ok(());
        };
        let input = ServerUpdateSettingsInput {
            patch,
            provider_instance_mutation: None,
            sparse_result: None,
            settings_defaults_digest: None,
        };
        live::command(|client| client.call::<methods::ServerUpdateSettings>(server, &input))
            .await?;
        Ok(())
    }
}
