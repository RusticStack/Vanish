//! What stops when the app takes its server with it.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use vanish_contracts::{Empty, QuitEffects, QuitEffectsError, ServerSettings, ThreadId};
use vanish_core::model::{Error, SettingsSource as _};
use vanish_core::react::held_for_limit_reset;
use vanish_db::rusqlite::Connection as Database;

use crate::host::records::now;
use crate::rpc::Connection;

fn count(conn: &Database, sql: &str) -> Result<u32, Error> {
    Ok(conn.prepare_cached(sql)?.query_row([], |row| row.get(0))?)
}

fn threads(conn: &Database, sql: &str) -> Result<Vec<ThreadId>, Error> {
    let mut statement = conn.prepare_cached(sql)?;
    let ids = statement.query_map([], |row| row.get::<_, String>(0))?;
    let ids = ids.collect::<Result<Vec<_>, _>>()?;
    Ok(ids
        .into_iter()
        .filter_map(|id| ThreadId::new(id).ok())
        .collect())
}

fn stored(conn: &Database, settings: &ServerSettings) -> Result<QuitEffects, Error> {
    let agents = count(
        conn,
        "SELECT count(DISTINCT thread_id) FROM runs
         WHERE status IN ('queued', 'preparing', 'starting', 'running', 'waiting')",
    )?;
    let mut waiting: BTreeSet<ThreadId> = threads(
        conn,
        "SELECT id FROM threads JOIN shell ON shell.thread_id = threads.id
         WHERE deleted_at IS NULL AND archived_at IS NULL AND settled_at IS NULL
           AND (json_array_length(shell.body, '$.pendingBackgroundTasks') > 0
             OR EXISTS (SELECT 1 FROM json_each(threads.body, '$.pullRequests')
                        WHERE json_extract(value, '$.watch') IS NOT NULL))",
    )?
    .into_iter()
    .collect();
    let limited = threads(
        conn,
        "SELECT id FROM threads WHERE json_extract(body, '$.limitRecovery') IS NOT NULL
           AND deleted_at IS NULL AND archived_at IS NULL",
    )?;
    waiting.extend(held_for_limit_reset(conn, &limited, settings, now())?);
    let workflows = if settings.workflows_enabled {
        count(
            conn,
            "SELECT count(*) FROM workflow_runs WHERE ended_at IS NULL",
        )?
    } else {
        0
    };
    Ok(QuitEffects {
        agents,
        workflows,
        watches: u32::try_from(waiting.len()).unwrap_or(u32::MAX),
        ..QuitEffects::default()
    })
}

pub(super) async fn effects(
    connection: Arc<Connection>,
    _: Empty,
) -> Result<QuitEffects, QuitEffectsError> {
    let failed = |message: String| QuitEffectsError {
        tag: Default::default(),
        message: format!("Vanish could not find out what would stop: {message}"),
    };
    let server = &connection.server;
    let settings = server.records.settings.settings();
    let stored = server
        .records
        .store
        .read(move |conn| stored(conn, &settings))
        .await;
    let tasks = server
        .scheduled
        .list()
        .await
        .map_err(|error| failed(error.message))?
        .tasks;
    let next = tasks
        .iter()
        .filter(|task| task.enabled && task.next_run_at.is_some())
        .count();
    Ok(QuitEffects {
        service: server.goes_on_alone(),
        schedules: u32::try_from(next).unwrap_or(u32::MAX),
        // The one that asks is among them.
        devices: server.connected.load(Ordering::Relaxed).saturating_sub(1),
        ..stored.map_err(|error| failed(error.to_string()))?
    })
}
