//! Which threads' settle scripts are running now. Those still queued are rows of the database.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use vanish_contracts::ThreadId;

/// Clean-up keeps the worktree of a thread in here: settling closed its terminals, so nothing
/// else shows that a script still needs it. Clones share everything.
#[derive(Clone, Default)]
pub struct SettleRuns {
    counts: Arc<Mutex<HashMap<ThreadId, usize>>>,
}

impl SettleRuns {
    fn counts(&self) -> MutexGuard<'_, HashMap<ThreadId, usize>> {
        self.counts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[must_use]
    pub fn track(&self, thread: &ThreadId) -> SettleRun {
        *self.counts().entry(thread.clone()).or_default() += 1;
        SettleRun {
            runs: self.clone(),
            thread: thread.clone(),
        }
    }

    #[must_use]
    pub fn has(&self, thread: &ThreadId) -> bool {
        self.counts().contains_key(thread)
    }
}

/// See [`SettleRuns::track`]. Dropping it ends the run.
pub struct SettleRun {
    runs: SettleRuns,
    thread: ThreadId,
}

impl Drop for SettleRun {
    fn drop(&mut self) {
        let mut counts = self.runs.counts();
        if let Some(count) = counts.get_mut(&self.thread) {
            *count -= 1;
            if *count == 0 {
                counts.remove(&self.thread);
            }
        }
    }
}
