//! Watching what runs inside the terminals.

use std::collections::HashSet;
use std::sync::{Arc, Weak};
use std::time::Duration;

use tokio::time::Instant;

use super::session::{Key, Quiet};
use super::terminal::Terminal;
use super::{Inner, TerminalManager, event, key_of};
use crate::inspect::{Activity, Table};
use crate::process::{foreground_group, process_table};
use crate::types::EventBody;

const MAX_INTERVAL: Duration = Duration::from_secs(60);
/// How often a terminal unchanged for two checks is looked at again: idle, or one command.
const IDLE_EVERY_TICKS: u32 = 30;
const STEADY_EVERY_TICKS: u32 = 5;
const QUERY_TIMEOUT: Duration = Duration::from_secs(15);
const CLOSE_QUERY_TIMEOUT: Duration =
    Duration::from_millis(if cfg!(windows) { 1500 } else { 1000 });

struct Candidate {
    key: Key,
    pid: u32,
    shell: Option<String>,
    terminal: Arc<Terminal>,
    mark: u64,
}

async fn table(timeout: Duration) -> Option<Table> {
    let query = tokio::task::spawn_blocking(process_table);
    match tokio::time::timeout(timeout, query).await {
        Ok(Ok(Ok(processes))) => Some(Table::new(processes)),
        Ok(Ok(Err(error))) => {
            tracing::warn!(%error, "failed to list processes");
            None
        }
        _ => {
            tracing::warn!("listing processes took too long");
            None
        }
    }
}

fn inspect(table: &Table, pid: u32, shell: Option<&str>) -> Activity {
    let activity = table.inspect(pid, shell, cfg!(windows), None);
    // Only shell-named childless children need the foreground group.
    if table.is_ambiguous(pid, &activity, cfg!(windows)) {
        return table.inspect(pid, shell, cfg!(windows), foreground_group(pid));
    }
    activity
}

impl Inner {
    fn running(&self, mut wanted: impl FnMut(&super::Session) -> bool) -> Vec<Candidate> {
        self.state()
            .sessions
            .iter()
            .filter_map(|(key, session)| {
                let terminal = session.running()?;
                wanted(session).then(|| Candidate {
                    key: key.clone(),
                    pid: terminal.pty.pid(),
                    shell: session.shell.clone(),
                    terminal: Arc::clone(terminal),
                    mark: session.activity_mark(),
                })
            })
            .collect()
    }

    /// The number of ticks until the next check is due for any running terminal.
    fn ticks_between_checks(&self) -> Option<u32> {
        self.state()
            .sessions
            .values()
            .filter_map(|session| {
                let terminal = session.running()?;
                let quiet = session.quiet.as_ref().filter(|q| {
                    q.idle_snapshots >= 2
                        && q.mark == session.activity_mark()
                        && Weak::as_ptr(&q.terminal) == Arc::as_ptr(terminal)
                });
                Some(match quiet {
                    None => 1,
                    Some(q) if q.process_key.is_none() => IDLE_EVERY_TICKS,
                    Some(_) => STEADY_EVERY_TICKS,
                })
            })
            .min()
    }

    fn record(&self, candidate: Candidate, activity: Activity) {
        let key = &candidate.key;
        let mut state = self.state();
        let Some(session) = state.sessions.get_mut(key) else {
            return;
        };
        if !session
            .running()
            .is_some_and(|t| Arc::ptr_eq(t, &candidate.terminal))
        {
            return;
        }
        self.options
            .host
            .terminal_processes(&key.0, &key.1, Some(&activity.pids));
        let previous = session.quiet.take();
        let mut mark = candidate.mark;
        let command = activity.command.filter(|_| activity.running);
        let process_key = activity.running.then(|| {
            let mut pids = activity.pids.clone();
            pids.sort_unstable();
            format!("{command:?}:{pids:?}")
        });
        let changed =
            session.has_running_subprocess != activity.running || session.child_label != command;
        let published = changed.then(|| {
            session.has_running_subprocess = activity.running;
            session.child_label = command;
            session.advance();
            // Only this poll's own event may advance the mark without waking it.
            mark += 1;
            let body = EventBody::Activity {
                has_running_subprocess: activity.running,
                label: session.label(),
                cols: None,
                rows: None,
            };
            (session.sequence, body)
        });
        if session.activity_mark() == mark {
            let weak = Arc::downgrade(&candidate.terminal);
            let unchanged = previous.is_some_and(|p| {
                p.terminal.ptr_eq(&weak) && p.mark == mark && p.process_key == process_key
            });
            session.quiet = Some(Quiet {
                terminal: weak,
                mark,
                process_key,
                idle_snapshots: if unchanged { 2 } else { 1 },
            });
        }
        if let Some((sequence, body)) = published {
            state.publish(event(key, Some(sequence), body));
        }
    }

    /// False when the process table could not be read.
    async fn check(&self) -> bool {
        let candidates = self.running(|_| true);
        let Some(table) = table(QUERY_TIMEOUT).await else {
            for session in self.state().sessions.values_mut() {
                session.quiet = None;
            }
            return false;
        };
        for candidate in candidates {
            let activity = inspect(&table, candidate.pid, candidate.shell.as_deref());
            self.record(candidate, activity);
        }
        true
    }
}

pub(super) async fn run(inner: Weak<Inner>) {
    let Some(started) = inner.upgrade().map(|i| Arc::clone(&i.started)) else {
        return;
    };
    let mut failures = 0u32;
    let mut skipped = 0;
    loop {
        let wait = {
            let Some(inner) = inner.upgrade() else {
                return;
            };
            match inner.ticks_between_checks() {
                None => None,
                Some(ticks) if skipped + 1 < ticks => {
                    skipped += 1;
                    failures = 0;
                    Some(inner.options.poll_interval)
                }
                Some(_) => {
                    skipped = 0;
                    let began = Instant::now();
                    failures = if inner.check().await {
                        0
                    } else {
                        (failures + 1).min(30)
                    };
                    let backoff = inner
                        .options
                        .poll_interval
                        .saturating_mul(2u32.saturating_pow(failures));
                    // At least four times the query, so a slow table never keeps this busy.
                    Some(backoff.max(began.elapsed() * 4).min(MAX_INTERVAL))
                }
            }
        };
        match wait {
            Some(wait) => tokio::time::sleep(wait).await,
            // A shell started since the check left a permit, so this cannot miss it.
            None => {
                failures = 0;
                started.notified().await;
            }
        }
    }
}

impl TerminalManager {
    /// Closes running terminals that have no command in them.
    pub async fn close_idle(
        &self,
        thread_id: &str,
        terminal_id: Option<&str>,
        expected_pid: Option<u32>,
    ) {
        let _thread = self.inner.lock_thread(thread_id).await;
        self.close_idle_locked(thread_id, terminal_id, expected_pid)
            .await;
    }

    async fn close_idle_locked(
        &self,
        thread_id: &str,
        terminal_id: Option<&str>,
        expected_pid: Option<u32>,
    ) {
        let candidates = self.inner.running(|s| {
            s.thread_id == thread_id
                && terminal_id.is_none_or(|id| s.terminal_id == id)
                && expected_pid.is_none_or(|pid| s.pid() == Some(pid))
        });
        if candidates.is_empty() {
            return;
        }
        // Read now, so a command started after the last poll still protects its terminal.
        let Some(table) = table(CLOSE_QUERY_TIMEOUT).await else {
            return;
        };
        for candidate in candidates {
            if inspect(&table, candidate.pid, candidate.shell.as_deref()).running {
                continue;
            }
            let unchanged = self
                .inner
                .state()
                .sessions
                .get(&candidate.key)
                .is_some_and(|s| s.activity_mark() == candidate.mark);
            if unchanged {
                self.inner.close_session(&candidate.key, false).await;
            }
        }
    }

    /// Closes the thread's stop-on-settle terminals, then its idle ones.
    pub async fn close_on_settle(&self, thread_id: &str) {
        {
            let _thread = self.inner.lock_thread(thread_id).await;
            let stopping: HashSet<Key> = self
                .inner
                .state()
                .sessions
                .values()
                .filter(|s| s.thread_id == thread_id && s.stop_on_settle)
                .map(|s| key_of(&s.thread_id, &s.terminal_id))
                .collect();
            for key in stopping {
                self.inner.close_session(&key, false).await;
            }
        }
        self.close_idle(thread_id, None, None).await;
    }

    /// Whether a command runs in a terminal that settling the thread would not stop anyway.
    pub async fn has_active_subprocess(&self, thread_id: &str) -> bool {
        let candidates = self
            .inner
            .running(|s| s.thread_id == thread_id && !s.stop_on_settle);
        if candidates.is_empty() {
            return false;
        }
        match table(CLOSE_QUERY_TIMEOUT).await {
            Some(table) => candidates
                .iter()
                .any(|c| inspect(&table, c.pid, c.shell.as_deref()).running),
            // A failed query falls back to the last poll's answer.
            None => {
                let state = self.inner.state();
                candidates.iter().any(|c| {
                    state
                        .sessions
                        .get(&c.key)
                        .is_some_and(|s| s.has_running_subprocess)
                })
            }
        }
    }
}
