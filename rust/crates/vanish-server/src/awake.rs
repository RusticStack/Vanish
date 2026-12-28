//! Keeps the computer from sleeping while agents work or checks of a watched pull request run. One that waits for a person does not
//! count: it can stay open for days.

use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::Path;
use std::time::Duration;

use sha2::{Digest as _, Sha256};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::watch;
use vanish_contracts::{OrchestrationV2PendingBackgroundTask, json};
use vanish_core::decide::background::task_holds_completion;
use vanish_core::model::{Error, EventExt as _, SettingsSource as _, StoredEvent};
use vanish_db::rusqlite::Connection;
use vanish_machine::KeepAwake;
use vanish_settings::settings::Settings;

use crate::host::records::Records;

// Only outstanding tasks matter. A native child can belong to a node or subagent
// without having an app thread of its own.
fn pending(conn: &Connection) -> Result<bool, Error> {
    let mut statement = conn.prepare_cached(
        "SELECT json_extract(p.body, '$.pendingBackgroundTasks')
         FROM records AS p INDEXED BY records_pending
         WHERE p.pending = 1 AND p.kind = 'provider_thread' AND (
            EXISTS (SELECT 1 FROM threads WHERE id IN (p.thread_id, p.owner_thread) AND deleted_at IS NULL)
            OR EXISTS (SELECT 1 FROM subagents AS s JOIN threads AS t ON t.id = s.thread_id
                       WHERE s.provider_thread_id = p.id AND t.deleted_at IS NULL))",
    )?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let body: String = row.get(0)?;
        let tasks: Vec<OrchestrationV2PendingBackgroundTask> =
            json::from_str(&body).map_err(|error| Error::StoredRecord {
                table: "provider_thread",
                cause: error.to_string(),
            })?;
        if tasks.iter().any(task_holds_completion) {
            return Ok(true);
        }
    }
    Ok(false)
}

// The awake watcher, lag recovery and shutdown all need the same yes/no answer.
// A finished run can still own an awaited command.
fn working(conn: &Connection) -> Result<bool, Error> {
    let live = conn
        .prepare_cached(
            "SELECT EXISTS (SELECT 1 FROM runs AS r INDEXED BY runs_live
             JOIN threads AS t ON t.id = r.thread_id
             WHERE r.status IN ('queued', 'preparing', 'starting', 'running', 'waiting')
               AND r.status IN ('preparing', 'starting', 'running') AND t.deleted_at IS NULL)",
        )?
        .query_row([], |row| row.get::<_, bool>(0))?;
    Ok(live || pending(conn)?)
}

/// Whether an agent works or a chat waits, so that no program may be replaced.
pub(crate) fn needs_programs(conn: &Connection) -> Result<bool, Error> {
    let runs = conn
        .prepare_cached(
            "SELECT EXISTS (SELECT 1 FROM runs
             WHERE status IN ('queued', 'preparing', 'starting', 'running', 'waiting'))",
        )?
        .query_row([], |row| row.get::<_, bool>(0))?;
    Ok(runs || pending(conn)?)
}

/// The file all Vanish servers of this user share on this computer. It is locked together by those
/// whose agents work, and alone by the one that replaces a program.
fn work_file(home: &Path) -> io::Result<File> {
    let user: String = Sha256::digest(home.to_string_lossy().as_bytes())
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let path = std::env::temp_dir().join(format!("vanish-work-{user}.lock"));
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
}

fn locked(home: &Path, lock: impl Fn(&File) -> Result<(), TryLockError>) -> Option<File> {
    let locked = work_file(home).and_then(|file| match lock(&file) {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => Err(error),
    });
    locked.unwrap_or_else(|error| {
        tracing::warn!(%error, "cannot tell other Vanish servers what works here");
        None
    })
}

/// Held while no agent of any Vanish server of this user works.
pub(crate) fn nobody_works(home: &Path) -> Option<File> {
    locked(home, File::try_lock)
}

/// Whether a chat may have begun or stopped to work with this.
fn can_change(stored: &StoredEvent) -> bool {
    matches!(
        stored.event.event_type(),
        "run.created"
            | "run.updated"
            | "provider-thread.updated"
            | "subagent.updated"
            | "thread.deleted"
    )
}

// There need not be another commit after a transient read error.
const RETRY: Duration = Duration::from_secs(5);

/// Resolves as soon as no chat works.
pub(crate) async fn at_rest(records: &Records) {
    let mut commits = records.store.subscribe();
    loop {
        match records.store.read(working).await {
            Ok(false) => return,
            Ok(true) => {}
            Err(error) => {
                tracing::warn!(%error, "could not tell which chats work");
                tokio::time::sleep(RETRY).await;
                continue;
            }
        }
        loop {
            match commits.recv().await {
                Ok(commit) if commit.events.iter().any(can_change) => break,
                Ok(_) => {}
                Err(RecvError::Lagged(_)) => break,
                Err(RecvError::Closed) => return,
            }
        }
    }
}

/// Runs until the server stops. A real server also tells others that its agents work.
pub(crate) async fn run(
    records: Records,
    settings: std::sync::Arc<Settings>,
    mut checks: watch::Receiver<bool>,
    working_now: watch::Sender<bool>,
    is_real: bool,
) {
    let keep = KeepAwake::new();
    let mut commits = records.store.subscribe();
    let mut changes = settings.subscribe();
    let mut busy = true;
    let mut retry = None;
    let mut look_again = true;
    let mut held = None;
    let mut work = None;
    loop {
        if std::mem::take(&mut look_again) {
            match records.store.read(working).await {
                Ok(now) => {
                    busy = now;
                    retry = None;
                }
                Err(error) => {
                    tracing::warn!(%error, "could not tell which chats work");
                    retry = Some(tokio::time::Instant::now() + RETRY);
                }
            }
        }
        if !busy {
            work = None;
        } else if is_real && work.is_none() {
            work = locked(&records.home, File::try_lock_shared);
        }
        let checking = *checks.borrow_and_update();
        let active = busy || checking;
        working_now.send_if_modified(|known| std::mem::replace(known, active) != active);
        let wanted = active && records.settings.settings().keep_awake_while_agents_work;
        if !wanted {
            held = None;
        } else if held.is_none() {
            held = Some(keep.hold());
        }
        tokio::select! {
            commit = commits.recv() => match commit {
                Ok(commit) => look_again = commit.events.iter().any(can_change),
                Err(RecvError::Lagged(_)) => look_again = true,
                Err(RecvError::Closed) => return,
            },
            () = async {
                if let Some(at) = retry {
                    tokio::time::sleep_until(at).await;
                }
            }, if retry.is_some() => look_again = true,
            Ok(()) = checks.changed() => {}
            change = changes.recv() => if matches!(change, Err(RecvError::Closed)) { return },
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn chat() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        for step in vanish_core::store::SCHEMA.steps {
            conn.execute_batch(step).unwrap();
        }
        conn.execute_batch(
            "INSERT INTO threads (id, project_id, root_id, updated_at, body)
             VALUES ('chat','p','chat',0,'{}');
             INSERT INTO runs (id, thread_id, ordinal, status, body)
             VALUES ('r', 'chat', 1, 'completed', '{}');",
        )
        .unwrap();
        conn
    }

    #[test]
    fn a_completed_turn_keeps_its_awaited_command_through_a_rescan() {
        let conn = chat();
        assert!(!working(&conn).unwrap());
        conn.execute_batch(
            r#"INSERT INTO records (thread_id, kind, id, pending, body)
               VALUES ('chat','provider_thread','agent',1,
                '{"pendingBackgroundTasks":[{"kind":"command","taskId":"build","awaited":true}]}');"#,
        ).unwrap();
        assert!(working(&conn).unwrap());
        assert!(needs_programs(&conn).unwrap());
        conn.execute_batch("UPDATE records SET owner_thread='chat', thread_id=''")
            .unwrap();
        assert!(working(&conn).unwrap());
        conn.execute_batch(
            "UPDATE records SET body=json_remove(body,'$.pendingBackgroundTasks[0].awaited')",
        )
        .unwrap();
        assert!(!working(&conn).unwrap());
        conn.execute_batch("UPDATE records SET pending=0; UPDATE runs SET status='waiting'")
            .unwrap();
        assert!(!working(&conn).unwrap());
        assert!(needs_programs(&conn).unwrap());
        conn.execute_batch("UPDATE runs SET status='running'")
            .unwrap();
        assert!(working(&conn).unwrap());
        conn.execute_batch("UPDATE threads SET deleted_at=1")
            .unwrap();
        assert!(!working(&conn).unwrap());
    }

    #[test]
    fn missing_work_information_is_an_error() {
        let conn = chat();
        conn.execute_batch(
            "INSERT INTO records (thread_id, kind, id, pending, body)
             VALUES ('chat','provider_thread','agent',1,'{}')",
        )
        .unwrap();
        assert!(working(&conn).is_err());
    }
}
