//! Keeps the computer from sleeping while agents work or checks of a watched pull request run. One that waits for a person does not
//! count: it can stay open for days.

use std::collections::HashSet;
use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::Path;

use sha2::{Digest as _, Sha256};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::watch;
use vanish_contracts::ThreadId;
use vanish_core::decide::background::task_holds_completion;
use vanish_core::model::{Error, EventExt as _, SettingsSource as _, StoredEvent};
use vanish_core::store::reads;
use vanish_db::rusqlite::Connection;
use vanish_machine::KeepAwake;
use vanish_settings::settings::Settings;

use crate::host::records::Records;

fn works(conn: &Connection, thread_id: &ThreadId) -> Result<bool, Error> {
    let deleted = reads::thread(conn, thread_id)?.is_none_or(|thread| thread.deleted_at.is_some());
    if deleted {
        return Ok(false);
    }
    let live = conn
        .prepare_cached(
            "SELECT EXISTS (SELECT 1 FROM runs WHERE thread_id = ?1
               AND status IN ('queued', 'preparing', 'starting', 'running', 'waiting')
               AND status IN ('preparing', 'starting', 'running'))",
        )?
        .query_row([thread_id.as_str()], |row| row.get::<_, bool>(0))?;
    Ok(live
        || reads::provider_threads(conn, thread_id)?
            .iter()
            .any(|thread| {
                thread
                    .pending_background_tasks
                    .iter()
                    .any(task_holds_completion)
            }))
}

/// The chats that work now.
fn working(conn: &Connection) -> Result<HashSet<ThreadId>, Error> {
    let mut statement = conn.prepare_cached(
        "SELECT DISTINCT thread_id FROM runs
         WHERE status IN ('queued', 'preparing', 'starting', 'running', 'waiting')",
    )?;
    let ids = statement.query_map([], |row| row.get::<_, String>(0))?;
    let mut found = HashSet::new();
    for id in ids {
        let Ok(id) = ThreadId::new(id?) else { continue };
        if works(conn, &id)? {
            found.insert(id);
        }
    }
    Ok(found)
}

/// Whether an agent works or a chat waits, so that no program may be replaced.
pub(crate) fn needs_programs(conn: &Connection) -> Result<bool, Error> {
    let runs = conn
        .prepare_cached(
            "SELECT EXISTS (SELECT 1 FROM runs
             WHERE status IN ('queued', 'preparing', 'starting', 'running', 'waiting'))",
        )?
        .query_row([], |row| row.get::<_, bool>(0))?;
    if runs {
        return Ok(true);
    }
    let mut statement = conn.prepare_cached(
        "SELECT DISTINCT thread_id FROM records WHERE pending = 1 AND kind = 'provider_thread'",
    )?;
    let ids = statement.query_map([], |row| row.get::<_, String>(0))?;
    for id in ids {
        if let Ok(id) = ThreadId::new(id?)
            && works(conn, &id)?
        {
            return Ok(true);
        }
    }
    Ok(false)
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
        "run.created" | "run.updated" | "provider-thread.updated" | "thread.deleted"
    )
}

/// Resolves as soon as no chat works.
pub(crate) async fn at_rest(records: &Records) {
    let mut commits = records.store.subscribe();
    loop {
        match records.store.read(working).await {
            Ok(busy) if busy.is_empty() => return,
            Ok(_) => {}
            Err(error) => tracing::warn!(%error, "could not tell which chats work"),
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
    is_real: bool,
) {
    let keep = KeepAwake::new();
    let mut commits = records.store.subscribe();
    let mut changes = settings.subscribe();
    let mut busy = HashSet::new();
    let mut look_again = true;
    let mut held = None;
    let mut work = None;
    loop {
        if std::mem::take(&mut look_again) {
            match records.store.read(working).await {
                Ok(now) => busy = now,
                Err(error) => tracing::warn!(%error, "could not tell which chats work"),
            }
        }
        if busy.is_empty() {
            work = None;
        } else if is_real && work.is_none() {
            work = locked(&records.home, File::try_lock_shared);
        }
        let wanted = (!busy.is_empty() || *checks.borrow_and_update())
            && records.settings.settings().keep_awake_while_agents_work;
        if !wanted {
            held = None;
        } else if held.is_none() {
            held = Some(keep.hold());
        }
        tokio::select! {
            commit = commits.recv() => match commit {
                Ok(commit) => {
                    let mut touched: Vec<ThreadId> = Vec::new();
                    for stored in &commit.events {
                        let id = stored.event.event_thread_id();
                        if can_change(stored) && !touched.contains(id) {
                            touched.push(id.clone());
                        }
                    }
                    for id in touched {
                        let thread = id.clone();
                        let works = records.store.read(move |conn| works(conn, &thread)).await;
                        if works.unwrap_or(false) {
                            busy.insert(id);
                        } else {
                            busy.remove(&id);
                        }
                    }
                }
                Err(RecvError::Lagged(_)) => look_again = true,
                Err(RecvError::Closed) => return,
            },
            Ok(()) = checks.changed() => {}
            change = changes.recv() => if matches!(change, Err(RecvError::Closed)) { return },
        }
    }
}
