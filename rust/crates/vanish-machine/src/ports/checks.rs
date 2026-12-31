//! One fresh snapshot for all sessions already waiting. Requests that arrive during
//! the read belong to the next batch; an old negative never answers a fresh check.

use std::collections::HashSet;
use std::sync::{Mutex, PoisonError};
use tokio::sync::oneshot;
use vanish_contracts::ThreadId;

use super::LocalServers;

pub(super) struct Check {
    #[cfg(unix)]
    thread: ThreadId,
    processes: Vec<u32>,
    answer: oneshot::Sender<Option<bool>>,
}

pub(super) type Queue = Mutex<Option<Vec<Check>>>;

impl LocalServers {
    /// Whether a command of this agent left a server running. None preserves the session
    /// on an incomplete process list or socket snapshot.
    pub async fn has_agent_server(&self, thread: &ThreadId, processes: Vec<u32>) -> Option<bool> {
        if !self.shared.is_enabled || (cfg!(windows) && processes.is_empty()) {
            return Some(false);
        }
        #[cfg(windows)]
        let _ = thread;
        let (answer, response) = oneshot::channel();
        let launch = {
            let mut queue = self
                .shared
                .checks
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let first = queue.is_none();
            queue.get_or_insert_default().push(Check {
                #[cfg(unix)]
                thread: thread.clone(),
                processes,
                answer,
            });
            first
        };
        if launch {
            tokio::spawn(self.clone().answer_checks());
        }
        response.await.ok().flatten()
    }

    async fn answer_checks(self) {
        loop {
            let pending = {
                let mut queue = self
                    .shared
                    .checks
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                let mut waiting = queue.take().unwrap_or_default();
                waiting.retain(|check| !check.answer.is_closed());
                if waiting.is_empty() {
                    return;
                }
                *queue = Some(Vec::new());
                waiting
            };
            // Dropping unanswered checks also reports an unknown result.
            let servers = self.clone();
            let _ = tokio::task::spawn_blocking(move || servers.answer(pending)).await;
        }
    }

    #[cfg(unix)]
    fn answer(&self, checks: Vec<Check>) {
        use super::agents::{self, Agent};
        let launches = self.launches();
        let mut pending = Vec::new();
        for check in checks {
            if check.processes.is_empty()
                && !launches
                    .iter()
                    .any(|launch| launch.thread_id.as_deref() == Some(check.thread.as_str()))
            {
                let _ = check.answer.send(Some(false));
            } else {
                pending.push(check);
            }
        }
        let relevant: Vec<_> = launches
            .into_iter()
            .filter(|launch| {
                pending.iter().any(|check| match check.processes.first() {
                    Some(pid) => launch.launcher == *pid,
                    None => launch.thread_id.as_deref() == Some(check.thread.as_str()),
                })
            })
            .collect();
        if relevant.is_empty() {
            return;
        }
        let Some((_, agents)) = agents::scan(relevant, HashSet::new()) else {
            return;
        };
        for check in pending {
            let active = Agent::activity(&agents, check.thread.as_str(), &check.processes);
            let _ = check.answer.send(active);
        }
    }

    #[cfg(windows)]
    fn answer(&self, pending: Vec<Check>) {
        use super::left_running::{is_driven_browser, is_of_a_command};
        let Some(snapshot) = super::listeners::snapshot(&HashSet::new()) else {
            return;
        };
        let listening: HashSet<_> = snapshot.listeners.iter().filter_map(|s| s.pid).collect();
        let mut table = None;
        for check in pending {
            let mut active = Some(false);
            for &pid in check
                .processes
                .iter()
                .skip(1)
                .filter(|&&pid| listening.contains(&pid))
            {
                let snapshot =
                    table.get_or_insert_with(|| vanish_terminal::process::process_table().ok());
                let command = snapshot
                    .as_deref()
                    .and_then(|table| is_of_a_command(table, &check.processes, pid));
                let server = command.and_then(|command| {
                    if command {
                        is_driven_browser(pid).map(|browser| !browser)
                    } else {
                        Some(false)
                    }
                });
                match server {
                    Some(true) => {
                        active = Some(true);
                        break;
                    }
                    None => active = None,
                    _ => {}
                }
            }
            let _ = check.answer.send(active);
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[tokio::test]
    async fn a_batch_shares_one_fresh_ownership_snapshot() {
        let servers = LocalServers::new(|| true);
        let count = Arc::new(AtomicUsize::new(0));
        let observed = Arc::clone(&count);
        let launches = move || {
            observed.fetch_add(1, Ordering::Relaxed);
            Vec::new()
        };
        assert!(servers.shared.launches.set(Box::new(launches)).is_ok());
        let thread = ThreadId::new("chat").unwrap();
        let batch = tokio::join!(
            servers.has_agent_server(&thread, vec![7]),
            servers.has_agent_server(&thread, vec![8]),
            servers.has_agent_server(&thread, vec![]),
        );
        assert_eq!(batch, (None, None, Some(false)));
        assert_eq!(count.load(Ordering::Relaxed), 1);
        assert_eq!(servers.has_agent_server(&thread, vec![7]).await, None);
        assert_eq!(count.load(Ordering::Relaxed), 2);
    }
}
