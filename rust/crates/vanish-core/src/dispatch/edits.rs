//! Waiting messages that somebody edits. Their old text must not go out, so they do not start by
//! themselves until the window lets go of them. Only this process knows of them.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Mutex, MutexGuard, PoisonError};

use tokio::sync::Notify;
use vanish_contracts::{DateTimeUtc, EditedMessage, RunId, ThreadId};

use super::{Dispatcher, StartQueued};

/// How long a message waits for a window that is gone: a phone changes its network, or its user
/// looks something up in another app.
const PATIENCE_MS: i64 = 2 * 60 * 1000;

struct Edited {
    thread_id: ThreadId,
    /// The connections of the windows it is edited in.
    windows: BTreeSet<String>,
    /// When it is given up, once the last of these is gone.
    until: Option<DateTimeUtc>,
}

#[derive(Default)]
pub(super) struct Edits {
    messages: Mutex<HashMap<RunId, Edited>>,
    abandoned: Notify,
}

impl Edits {
    fn messages(&self) -> MutexGuard<'_, HashMap<RunId, Edited>> {
        self.messages.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn runs(&self) -> HashSet<RunId> {
        self.messages().keys().cloned().collect()
    }
}

impl Dispatcher {
    /// What is edited in the window of `connection` now. What was before and no longer is may start.
    pub async fn edited_messages(&self, connection: &str, edited: Vec<EditedMessage>) {
        let mut over = Vec::new();
        {
            let mut messages = self.state.edits.messages();
            messages.retain(|run_id, message| {
                let is_over = !edited.iter().any(|edit| edit.run_id == *run_id)
                    && message.windows.remove(connection)
                    && message.windows.is_empty();
                if is_over {
                    over.push(message.thread_id.clone());
                }
                !is_over
            });
            for edit in edited {
                let message = messages.entry(edit.run_id).or_insert_with(|| Edited {
                    thread_id: edit.thread_id,
                    windows: BTreeSet::new(),
                    until: None,
                });
                message.windows.insert(connection.to_owned());
                message.until = None;
            }
        }
        self.start_edited(over).await;
    }

    /// The window of `connection` is gone, perhaps only for a moment.
    pub fn window_gone(&self, connection: &str) {
        let now = self.env.clock.now().epoch_millis();
        let until = DateTimeUtc::from_epoch_millis(now.saturating_add(PATIENCE_MS)).ok();
        let mut any = false;
        for message in self.state.edits.messages().values_mut() {
            if message.windows.remove(connection) && message.windows.is_empty() {
                message.until = until;
                any = true;
            }
        }
        if any {
            self.state.edits.abandoned.notify_one();
        }
    }

    /// When the first abandoned edit is given up.
    pub(crate) fn edits_due(&self) -> Option<DateTimeUtc> {
        let messages = self.state.edits.messages();
        messages.values().filter_map(|message| message.until).min()
    }

    /// Resolves once [`Self::edits_due`] changed.
    pub(crate) async fn edit_abandoned(&self) {
        self.state.edits.abandoned.notified().await;
    }

    pub(crate) async fn give_up_edits(&self) {
        let now = self.env.clock.now();
        let mut over = Vec::new();
        self.state.edits.messages().retain(|_, message| {
            let is_over = message.until.is_some_and(|until| until <= now);
            if is_over {
                over.push(message.thread_id.clone());
            }
            !is_over
        });
        self.start_edited(over).await;
    }

    pub(crate) fn is_edited(&self, run_id: &RunId) -> bool {
        self.state.edits.messages().contains_key(run_id)
    }

    /// The turn before them may have ended meanwhile.
    async fn start_edited(&self, threads: Vec<ThreadId>) {
        for thread_id in threads {
            let why = StartQueued {
                latest_run_ended: true,
                ..StartQueued::default()
            };
            if let Err(error) = self.start_next_queued_run(&thread_id, why).await {
                tracing::warn!(thread = %thread_id, %error, "queue not started after an edit");
            }
        }
    }
}
