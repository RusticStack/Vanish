//! What a server does now, what it used, which version it is and where its log is. The words and
//! rules are in `vanish_client::settings::diagnostics`.

use nsh_core::prelude::*;
use vanish_client::contracts::{
    BackgroundService, BackgroundServiceChange, BackgroundServiceState, Empty,
    ResourceTelemetryHistory, ResourceTelemetrySnapshot, methods,
};
use vanish_client::settings::diagnostics;
use vanish_client::{FeedEvent, ServerKey};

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
        let all = &snapshot.groups.all_vanish;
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

/// What a server is, for a report about a fault, and where its log is.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ServerFacts {
    /// The version of Vanish it runs.
    pub version: String,
    /// Such as "Windows x64".
    pub system: String,
    /// The folder of its log, on that server.
    pub logs: String,
}

impl From<diagnostics::Facts> for ServerFacts {
    fn from(facts: diagnostics::Facts) -> Self {
        Self {
            version: facts.version,
            system: facts.system,
            logs: facts.logs,
        }
    }
}

thread_local! {
    static FACTS: Area<(), Option<ServerFacts>> = Area::new(
        |changes| changes.config,
        |_, _| Vec::new(),
        |client, at, ()| {
            let server = client.server(&at.server)?;
            diagnostics::facts(&server).map(ServerFacts::from)
        },
    );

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

/// What a server does and what it used.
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
            client
                .call::<methods::ServerGetResourceTelemetryHistory>(ServerKey::new(server), &input)
        })
        .await?;
        Ok(UseHistory::from(&history))
    }

    /// Shows the folder of the logs in the file manager.
    pub async fn open_logs(server: String) -> Result<(), String> {
        let server = ServerKey::new(server);
        let known = area::known(&server)?;
        let input = diagnostics::open_logs_input(&known)?;
        live::command(|client| client.call::<methods::ShellOpenInEditor>(server, &input)).await
    }
}

/// Whether a server starts with its computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum ServiceState {
    /// This computer cannot do it.
    Unavailable,
    /// Nobody chose it.
    Off,
    /// It does.
    On,
    /// It was chosen and does not work as it should.
    Broken,
}

/// What a server's computer says about starting it.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ServerService {
    /// Whether it does.
    pub state: ServiceState,
    /// Why this computer cannot do it, or what helps.
    pub problem: Option<String>,
}

impl From<BackgroundService> for ServerService {
    fn from(service: BackgroundService) -> Self {
        Self {
            state: match service.state {
                BackgroundServiceState::Unavailable => ServiceState::Unavailable,
                BackgroundServiceState::Off => ServiceState::Off,
                BackgroundServiceState::On => ServiceState::On,
                BackgroundServiceState::Broken => ServiceState::Broken,
            },
            problem: service.problem,
        }
    }
}

/// Which version a server is, where its log is, and whether it starts with its computer.
#[module]
pub struct ServerInfo;

#[module]
impl ServerInfo {
    /// Null until the server has told it.
    pub fn now(server: String) -> Option<ServerFacts> {
        area::now(&FACTS, &At::server(server))
    }

    /// Whether it starts with its computer.
    pub async fn service(server: String) -> Result<ServerService, String> {
        let server = ServerKey::new(server);
        live::command(|client| {
            client.call::<methods::ServerGetBackgroundService>(server, &Empty {})
        })
        .await
        .map(ServerService::from)
    }

    /// Makes it start with its computer, or not. The server that runs goes on either way.
    pub async fn set_service(server: String, enabled: bool) -> Result<ServerService, String> {
        let (server, input) = (ServerKey::new(server), BackgroundServiceChange { enabled });
        live::command(|client| client.call::<methods::ServerSetBackgroundService>(server, &input))
            .await
            .map(ServerService::from)
    }

    /// Hears every later state.
    pub fn on_change(
        server: String,
        #[args(facts)] listener: Callback<Option<ServerFacts>>,
    ) -> Stop {
        area::on_change(&FACTS, At::server(server), listener)
    }
}
