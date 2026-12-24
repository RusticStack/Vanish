//! What the core asks of the server when a chat is sent something from outside its window.

use std::sync::Arc;

use vanish_contracts::OrchestrationV2AppThread;
use vanish_core::model::BoxFuture;
use vanish_core::threads::ThreadHost;
use vanish_workspace::restore::Restorer;

use super::terminals::restore_thread;
use crate::rpc::blocking;

pub(crate) struct ChatHost {
    pub(crate) restorer: Arc<Restorer>,
}

impl ThreadHost for ChatHost {
    /// Its setup script runs when the turn starts.
    fn restore_worktree<'a>(
        &'a self,
        thread: &'a OrchestrationV2AppThread,
    ) -> BoxFuture<'a, Result<(), String>> {
        let (restorer, thread) = (Arc::clone(&self.restorer), restore_thread(thread));
        Box::pin(blocking(move || {
            restorer.restore(&thread).map_err(|error| error.to_string())
        }))
    }
}
