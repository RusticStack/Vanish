//! The settle script of a project: run once per settlement, in the worktree the chat worked in,
//! when no other open chat needs that worktree (`PendingSettleScripts.ts` and the script half of
//! `ThreadSettlementService.ts`).
//!
//! A row of `settle_scripts` is written with the settlement and stays until the script's command
//! reached its shell, so a restart in between runs it again.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::Notify;
use vanish_contracts::{OrchestrationV2AppThread, ThreadId};
use vanish_db::rusqlite::{Connection, OptionalExtension as _, params};

use super::candidates::is_settled;
use super::{ScriptRun, SettleScript, Settling};
use crate::model::Error;
use crate::store::{Store, reads};

/// A script that never ends goes on, but holds the next one back only this long.
const PATIENCE: Duration = Duration::from_secs(5 * 60);

pub(super) const IN_WORKTREE: &str =
    "SELECT body FROM threads WHERE worktree = ?1 AND deleted_at IS NULL";

/// One settlement: a chat that settles again has another one.
type Settlement = (ThreadId, i64);

#[derive(Default)]
struct State {
    /// Mirrors the table.
    waiting: HashMap<ThreadId, i64>,
    running: Option<ThreadId>,
    /// Settled a moment ago. A script waits until their terminals are closed, which would close
    /// its own too.
    closing: HashSet<ThreadId>,
    /// Something changed that may let a held script run.
    retry: bool,
}

/// The scripts that wait or run.
#[derive(Default)]
pub(super) struct Scripts {
    state: Mutex<State>,
    changed: Notify,
    #[cfg(feature = "testing")]
    quiet: Quiet,
}

/// How far the worker got, for tests.
#[cfg(feature = "testing")]
#[derive(Default)]
struct Quiet {
    asked: std::sync::atomic::AtomicU64,
    done: tokio::sync::watch::Sender<u64>,
}

/// What is to be done about a waiting script.
enum Step {
    /// There is nothing to run any more.
    Drop,
    /// Another open chat works in the worktree.
    Hold,
    Run(Box<Ready>),
}

struct Ready {
    thread: OrchestrationV2AppThread,
    worktree: String,
    /// The settled chats of the same worktree, whose scripts this one stands for.
    covers: Vec<Settlement>,
}

fn settlement(thread: &OrchestrationV2AppThread) -> Option<Settlement> {
    let settled_at = thread.settled_at.filter(|_| is_settled(thread))?;
    Some((thread.id.clone(), settled_at.epoch_millis()))
}

/// Whether another open chat still needs the worktree. A child leaves the cleanup to a parent
/// that is there, archived or not.
fn is_used_by_others(thread_id: &ThreadId, threads: &[OrchestrationV2AppThread]) -> bool {
    let is_there = |id: &ThreadId| threads.iter().any(|thread| thread.id == *id);
    threads.iter().any(|other| {
        other.id != *thread_id
            && other.archived_at.is_none()
            && !is_settled(other)
            && !other
                .lineage
                .parent_thread_id
                .as_ref()
                .is_some_and(is_there)
    })
}

/// The settlement whose script a chat waits for.
fn stored_one(conn: &Connection, thread_id: &ThreadId) -> Result<Option<i64>, Error> {
    Ok(conn
        .prepare_cached("SELECT settled_at FROM settle_scripts WHERE thread_id = ?1")?
        .query_row([thread_id.as_str()], |row| row.get(0))
        .optional()?)
}

fn next_step(conn: &Connection, (thread_id, settled_at): &Settlement) -> Result<Step, Error> {
    if stored_one(conn, thread_id)? != Some(*settled_at) {
        return Ok(Step::Drop);
    }
    let Some(thread) = reads::thread(conn, thread_id)? else {
        return Ok(Step::Drop);
    };
    if settlement(&thread).is_none_or(|(_, stored_at)| stored_at != *settled_at) {
        return Ok(Step::Drop);
    }
    let Some(worktree) = thread.worktree_path.clone() else {
        return Ok(Step::Drop);
    };
    // The parent's worktree belongs to the parent.
    if let Some(parent) = &thread.lineage.parent_thread_id
        && reads::thread(conn, parent)?
            .is_some_and(|parent| parent.worktree_path.as_deref() == Some(worktree.as_str()))
    {
        return Ok(Step::Drop);
    }
    let others = crate::store::many(conn, "threads", IN_WORKTREE, [worktree.as_str()])?;
    if is_used_by_others(thread_id, &others) {
        return Ok(Step::Hold);
    }
    Ok(Step::Run(Box::new(Ready {
        covers: others.iter().filter_map(settlement).collect(),
        thread,
        worktree,
    })))
}

fn stored(conn: &Connection) -> Result<HashMap<ThreadId, i64>, Error> {
    let mut statement = conn.prepare_cached("SELECT thread_id, settled_at FROM settle_scripts")?;
    let rows = statement
        .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows
        .into_iter()
        .filter_map(|(id, settled_at)| Some((ThreadId::new(id).ok()?, settled_at)))
        .collect())
}

impl Scripts {
    /// With the scripts that had not started when the server stopped.
    pub(super) async fn load(store: &Store) -> Result<Self, Error> {
        let scripts = Self::default();
        scripts.state().waiting = store.read(stored).await?;
        Ok(scripts)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn waits(&self, thread_id: &ThreadId) -> bool {
        let state = self.state();
        state.waiting.contains_key(thread_id) || state.running.as_ref() == Some(thread_id)
    }

    fn still_waits(&self, (thread_id, settled_at): &Settlement) -> bool {
        self.state().waiting.get(thread_id) == Some(settled_at)
    }

    /// A chat settled: its script waits until [`Self::closed`].
    pub(super) fn settled(&self, thread: &OrchestrationV2AppThread) {
        let mut state = self.state();
        if let Some(settled_at) = thread.settled_at.filter(|_| thread.worktree_path.is_some()) {
            // Whether there is one is for the store to say, when its turn comes.
            state
                .waiting
                .insert(thread.id.clone(), settled_at.epoch_millis());
            state.closing.insert(thread.id.clone());
        }
    }

    /// Its terminals are closed.
    pub(super) fn closed(&self, thread_id: &ThreadId) {
        self.state().closing.remove(thread_id);
        self.changed.notify_one();
    }

    /// A chat settled, moved or went, so a worktree may be free now.
    pub(super) fn retry(&self) {
        let mut state = self.state();
        if !state.waiting.is_empty() {
            state.retry = true;
            self.changed.notify_one();
        }
    }

    /// A chat was reopened, moved or deleted: a script that has not started may not start.
    pub(super) async fn check(&self, store: &Store, thread_id: &ThreadId) {
        if self.state().waiting.contains_key(thread_id) {
            let id = thread_id.clone();
            match store.read(move |conn| stored_one(conn, &id)).await {
                Ok(Some(_)) => {}
                Ok(None) => {
                    self.state().waiting.remove(thread_id);
                }
                Err(error) => {
                    tracing::warn!(thread = %thread_id, %error, "a settle script was not looked up");
                }
            }
        }
        self.retry();
    }

    /// Waits until no script can start.
    #[cfg(feature = "testing")]
    pub(super) async fn quiet(&self) {
        let mut done = self.quiet.done.subscribe();
        let asked = self
            .quiet
            .asked
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            + 1;
        self.changed.notify_one();
        // The worker ends only with the server.
        let _ = done.wait_for(|done| *done >= asked).await;
    }

    /// Only this settlement's: a later one of the same chat stays.
    async fn forget(&self, store: &Store, settlements: Vec<Settlement>) {
        let rows = settlements.clone();
        let deleted = store
            .transact(move |tx| {
                for (thread_id, settled_at) in &rows {
                    tx.conn().execute(
                        "DELETE FROM settle_scripts
                         WHERE thread_id = ?1 AND settled_at = ?2",
                        params![thread_id.as_str(), settled_at],
                    )?;
                }
                Ok(())
            })
            .await;
        if let Err(error) = deleted {
            // The worktree stays protected; the script runs again after a restart.
            tracing::warn!(%error, "a settle script could not be taken off the list");
            return;
        }
        let mut state = self.state();
        for (thread_id, settled_at) in settlements {
            if state.waiting.get(&thread_id) == Some(&settled_at) {
                state.waiting.remove(&thread_id);
            }
        }
    }
}

impl Settling {
    /// Runs the waiting scripts one at a time: one may clean up across the repository, and many
    /// chats can settle at once.
    pub(super) async fn run_scripts(&self) {
        let mut held: HashSet<Settlement> = HashSet::new();
        // Their command did not reach a shell. A restart or another settlement tries again.
        let mut unwritten: HashSet<Settlement> = HashSet::new();
        loop {
            #[cfg(feature = "testing")]
            let asked = self
                .scripts
                .quiet
                .asked
                .load(std::sync::atomic::Ordering::SeqCst);
            let next = {
                let mut state = self.scripts.state();
                if std::mem::take(&mut state.retry) {
                    held.clear();
                }
                let waiting = state.waiting.iter().map(|(id, at)| (id.clone(), *at));
                let next = waiting
                    .filter(|one| !state.closing.contains(&one.0))
                    .filter(|one| !held.contains(one) && !unwritten.contains(one))
                    .min_by_key(|(_, settled_at)| *settled_at);
                state.running = next.as_ref().map(|(id, _)| id.clone());
                next
            };
            let Some(settlement) = next else {
                #[cfg(feature = "testing")]
                self.scripts.quiet.done.send_replace(asked);
                self.scripts.changed.notified().await;
                continue;
            };
            let read = settlement.clone();
            let step = self
                .env
                .store
                .read(move |conn| next_step(conn, &read))
                .await;
            match step {
                Ok(Step::Hold) => {
                    held.insert(settlement);
                }
                Ok(Step::Run(ready)) => {
                    if !self.run_script(&settlement, *ready).await {
                        unwritten.insert(settlement);
                    }
                }
                Ok(Step::Drop) => self.drop_script(settlement).await,
                Err(error) => {
                    tracing::warn!(thread = %settlement.0, %error, "a settle script was not run");
                    self.drop_script(settlement).await;
                }
            }
        }
    }

    async fn drop_script(&self, settlement: Settlement) {
        self.scripts.forget(&self.env.store, vec![settlement]).await;
    }

    /// Returns false when the script waits on because its command never reached a shell.
    async fn run_script(&self, settlement: &Settlement, ready: Ready) -> bool {
        let thread_id = &settlement.0;
        let worktree = ready.worktree.clone();
        if !tokio::fs::try_exists(Path::new(&worktree))
            .await
            .unwrap_or(false)
        {
            tracing::info!(thread = %thread_id, worktree, "no settle script ran: the worktree is gone");
            self.drop_script(settlement.clone()).await;
            return true;
        }
        let may_write = {
            let (scripts, settlement) = (Arc::clone(&self.scripts), settlement.clone());
            Arc::new(move || scripts.still_waits(&settlement))
        };
        let run = self.host.run_settle_script(SettleScript {
            thread: ready.thread,
            worktree,
            may_write,
        });
        let (written, completed) = match run.await {
            Ok(ScriptRun::Started { written, completed }) => (written, completed),
            Ok(ScriptRun::NotStarted) => {
                self.drop_script(settlement.clone()).await;
                return true;
            }
            Err(error) => {
                // It would fail again at every start.
                tracing::warn!(thread = %thread_id, %error, "a settle script failed to start");
                self.drop_script(settlement.clone()).await;
                return true;
            }
        };
        // Dropping it would close the script's terminal, so only the wait has an end.
        let mut completed = tokio::spawn(completed);
        let was_written = written.await;
        if was_written {
            self.scripts.forget(&self.env.store, ready.covers).await;
        }
        if tokio::time::timeout(PATIENCE, &mut completed)
            .await
            .is_err()
        {
            tracing::warn!(thread = %thread_id, "a settle script still runs; the next one starts");
        }
        was_written || !self.scripts.still_waits(settlement)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use serde_json::{Value, json};

    use super::*;
    use crate::testing::decode;

    fn thread(id: &str, parent: Option<&str>, fields: Value) -> OrchestrationV2AppThread {
        let mut thread = json!({
            "createdBy": "user", "creationSource": "web", "id": id, "projectId": "project-1",
            "title": id, "providerInstanceId": "codex",
            "modelSelection": { "instanceId": "codex", "model": "gpt-5" },
            "runtimeMode": "full-access", "interactionMode": "default", "branch": null,
            "worktreePath": "/tree", "activeProviderThreadId": null, "forkedFrom": null,
            "lineage": {
                "parentThreadId": parent, "rootThreadId": parent.unwrap_or(id),
                "relationshipToParent": parent.map(|_| "subagent"),
            },
            "createdAt": "2026-01-01T00:00:00.000Z", "updatedAt": "2026-01-01T00:00:00.000Z",
            "archivedAt": null, "deletedAt": null,
        });
        for (name, value) in fields.as_object().unwrap() {
            thread[name] = value.clone();
        }
        decode(&thread, "thread").unwrap()
    }

    #[test]
    fn only_the_last_open_chat_of_a_worktree_frees_it() {
        let id = ThreadId::new("settling").unwrap();
        let used = |other: Vec<OrchestrationV2AppThread>| is_used_by_others(&id, &other);
        assert!(used(vec![thread("open", None, json!({}))]));
        assert!(!used(vec![thread(
            "done",
            None,
            json!({ "settledOverride": "settled" })
        )]));
        let itself = thread("settling", None, json!({ "settledOverride": "settled" }));
        assert!(!used(vec![
            itself,
            thread("child", Some("settling"), json!({}))
        ]));
        let archived = json!({ "archivedAt": "2026-01-02T00:00:00.000Z" });
        let children = vec![
            thread("gone", None, archived),
            thread("child", Some("gone"), json!({})),
        ];
        assert!(!used(children));
        assert!(used(vec![thread("child", Some("elsewhere"), json!({}))]));
    }
}
