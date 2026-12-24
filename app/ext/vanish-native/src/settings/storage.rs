//! What a server's cleanup did, and the space its database can give back.

use nsh_core::prelude::*;
use vanish_client::contracts::{
    DatabaseStorageStatus, DateTimeUtc, Empty, StorageCleanupReport,
    StorageCleanupReportEntryKind as ReportKind, StorageCleanupReportEntryOutcome as ReportOutcome,
    methods,
};
use vanish_client::settings::storage;
use vanish_client::{FeedEvent, ServerKey};

use super::area::{self, Area, At};
use crate::live;

/// What was cleaned up.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PropEnum)]
pub enum CleanupKind {
    /// The folder of a thread.
    #[default]
    Worktree,
    /// Pictures and recordings of the browser.
    BrowserArtifacts,
    /// Old log files.
    Logs,
}

/// What became of it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PropEnum)]
pub enum CleanupOutcome {
    /// It is gone.
    #[default]
    Removed,
    /// A rule kept it.
    Kept,
    /// It should be gone and is not.
    Failed,
}

/// One thing the cleanup looked at.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct CleanupEntry {
    /// Names it in the list.
    pub key: String,
    /// What it is.
    pub kind: CleanupKind,
    /// What became of it.
    pub outcome: CleanupOutcome,
    /// Its name.
    pub name: String,
    /// Why.
    pub reason: String,
    /// Where it is.
    pub path: Option<String>,
    /// The title of its thread.
    pub thread: Option<String>,
    /// How large it is.
    pub bytes: Option<f64>,
    /// How many files it has.
    pub files: Option<f64>,
}

/// One run of the cleanup.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct CleanupRun {
    /// Epoch milliseconds.
    pub finished_at: f64,
    /// How many things are gone.
    pub removed: f64,
    /// How many a rule kept.
    pub kept: f64,
    /// How many could not be removed.
    pub failed: f64,
    /// The space that is free again.
    pub bytes_freed: f64,
    /// How many are not in `entries`.
    pub omitted: f64,
    /// What it looked at.
    pub entries: Vec<CleanupEntry>,
}

/// What is known of a server's cleanup.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct CleanupState {
    /// The last run; none when there was none.
    pub last: Option<CleanupRun>,
}

impl From<&StorageCleanupReport> for CleanupRun {
    fn from(report: &StorageCleanupReport) -> Self {
        let entries = report.entries.iter().enumerate();
        #[allow(clippy::cast_precision_loss)]
        let finished_at = report
            .finished_at
            .parse::<DateTimeUtc>()
            .map_or(0.0, |at| at.epoch_millis() as f64);
        Self {
            finished_at,
            removed: report.counts.removed,
            kept: report.counts.kept,
            failed: report.counts.failed,
            bytes_freed: report.bytes_freed,
            omitted: report.omitted_count,
            entries: entries
                .map(|(index, entry)| CleanupEntry {
                    key: index.to_string(),
                    kind: match entry.kind {
                        ReportKind::Worktree => CleanupKind::Worktree,
                        ReportKind::BrowserArtifacts => CleanupKind::BrowserArtifacts,
                        ReportKind::Logs => CleanupKind::Logs,
                    },
                    outcome: match entry.outcome {
                        ReportOutcome::Removed => CleanupOutcome::Removed,
                        ReportOutcome::Kept => CleanupOutcome::Kept,
                        ReportOutcome::Failed => CleanupOutcome::Failed,
                    },
                    name: storage::entry_name(entry),
                    reason: entry.reason.clone(),
                    path: entry.path.clone(),
                    thread: entry.thread_title.clone(),
                    bytes: entry.bytes,
                    files: entry.files,
                })
                .collect(),
        }
    }
}

thread_local! {
    static CLEANUP: Area<Option<CleanupState>, Option<CleanupState>> = Area::new(
        |_| false,
        |client, at| {
            vec![area::source::<methods::ServerGetStorageCleanupReport, _>(
                client,
                &at.server,
                &Empty {},
                |state: &mut Option<CleanupState>, event| {
                    if let FeedEvent::Value(report) = event {
                        *state = Some(CleanupState {
                            last: report.as_ref().map(CleanupRun::from),
                        });
                    }
                },
            )]
        },
        |_, _, state| state.clone(),
    );
    static SPACE: Area<Option<DatabaseSpace>, Option<DatabaseSpace>> = Area::new(
        |_| false,
        |client, at| {
            vec![area::source::<methods::ServerGetDatabaseStorage, _>(
                client,
                &at.server,
                &Empty {},
                |state: &mut Option<DatabaseSpace>, event| {
                    if let FeedEvent::Value(status) = event {
                        *state = status
                            .filter(storage::worth_reclaiming)
                            .map(DatabaseSpace::from);
                    }
                },
            )]
        },
        |_, _, state| state.clone(),
    );
}

/// The cleanup of a server's old files.
#[module]
pub struct Cleanup;

#[module]
impl Cleanup {
    /// The last run, or null while the server has not said.
    pub fn now(server: String) -> Option<CleanupState> {
        area::now(&CLEANUP, &At::server(server))
    }

    /// Hears every later run.
    pub fn on_change(
        server: String,
        #[args(state)] listener: Callback<Option<CleanupState>>,
    ) -> Stop {
        area::on_change(&CLEANUP, At::server(server), listener)
    }

    /// Cleans up now, by the saved rules.
    pub async fn run(server: String) -> Result<(), String> {
        let at = At::server(server);
        let report = live::command(|client| {
            client.call::<methods::ServerRunStorageCleanup>(at.server.clone(), &Empty {})
        })
        .await?;
        let last = Some(CleanupRun::from(&report));
        area::change(&CLEANUP, &at, |state| *state = Some(CleanupState { last }));
        Ok(())
    }
}

/// Space of deleted history that a server's database still holds.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct DatabaseSpace {
    /// How much, in bytes.
    pub reclaimable: f64,
    /// The server can free it itself; otherwise somebody runs `command`.
    pub can_reclaim: bool,
    /// The command that frees it.
    pub command: String,
    /// How long the server is away for it.
    pub minutes: f64,
    /// Why the last attempt failed.
    pub failure: Option<String>,
}

impl From<DatabaseStorageStatus> for DatabaseSpace {
    fn from(status: DatabaseStorageStatus) -> Self {
        Self {
            reclaimable: status.reclaimable_bytes,
            can_reclaim: status.can_reclaim == Some(true),
            minutes: storage::reclaim_minutes(&status),
            command: status.compact_command,
            failure: status.reclaim_failure,
        }
    }
}

/// The database of a server.
#[module]
pub struct Database;

#[module]
impl Database {
    /// The space it can give back, or null when it is not worth a restart.
    pub fn now(server: String) -> Option<DatabaseSpace> {
        area::now(&SPACE, &At::server(server))
    }

    /// Hears every later state.
    pub fn on_change(
        server: String,
        #[args(space)] listener: Callback<Option<DatabaseSpace>>,
    ) -> Stop {
        area::on_change(&SPACE, At::server(server), listener)
    }

    /// Restarts the server and frees the space.
    pub async fn reclaim(server: String) -> Result<(), String> {
        live::command(|client| {
            client.call::<methods::ServerReclaimDatabaseSpace>(ServerKey::new(server), &Empty {})
        })
        .await
    }
}
