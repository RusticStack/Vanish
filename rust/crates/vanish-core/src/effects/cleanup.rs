//! What follows a detach or a deleted thread: releasing the provider session, removing what
//! the thread said and the files only it used.

use std::collections::HashSet;

use vanish_contracts::{ProviderSessionId, RunId, ThreadId};

use super::delivery::wire;
use super::{Effects, Failure};
use crate::store::reads;

const NOT_RELEASED: &str =
    "The previous provider did not release this conversation. Wait a moment and try again.";

impl Effects {
    /// `provider-session.detach`. With `handoff_run_id` a run of another provider waits for the
    /// session to let go, and fails when it does not.
    pub(super) async fn detach_session(
        &self,
        thread_id: &ThreadId,
        session_id: &ProviderSessionId,
        detail: Option<String>,
        handoff_run_id: Option<&RunId>,
    ) -> Result<(), Failure> {
        let Some(run_id) = handoff_run_id else {
            self.inner
                .sessions
                .detach(session_id, thread_id, detail)
                .await?;
            return Ok(());
        };
        let id = run_id.clone();
        let run = self
            .inner
            .env
            .store
            .read(move |conn| reads::run(conn, &id))
            .await?;
        if run.is_none_or(|run| wire(&run.status) != "starting") {
            return Ok(());
        }
        if let Err(error) = self
            .inner
            .sessions
            .detach(session_id, thread_id, detail)
            .await
        {
            tracing::warn!(%run_id, %error, "Provider account handoff could not release the source thread");
            self.fail_start(thread_id, run_id, NOT_RELEASED).await?;
        }
        Ok(())
    }

    /// `thread-content.purge`.
    pub(super) async fn purge(&self, thread_id: &ThreadId) -> Result<(), Failure> {
        self.inner.env.store.purge_deleted_thread(thread_id).await?;
        Ok(())
    }

    /// Deleted threads an earlier run of the server could not purge yet, because something
    /// still read them. Once per start.
    pub(super) async fn purge_left_over(&self) {
        let store = &self.inner.env.store;
        let threads = match store.read(reads::unpurged_thread_ids).await {
            Ok(threads) => threads,
            Err(error) => {
                tracing::error!(%error, "what deleted chats left behind could not be read");
                return;
            }
        };
        for thread_id in threads {
            if let Err(error) = store.purge_deleted_thread(&thread_id).await {
                tracing::error!(%thread_id, %error, "a deleted chat could not be cleared");
            }
        }
    }

    /// `attachment.cleanup`. With `skip_referenced`, a file another message or answer shares
    /// stays, as one a stale queued edit may restore does.
    pub(super) async fn cleanup_attachments(
        &self,
        thread_id: &ThreadId,
        attachment_ids: &[String],
        skip_referenced: bool,
    ) -> Result<(), Failure> {
        let referenced: HashSet<String> = if skip_referenced {
            let id = thread_id.clone();
            self.inner
                .env
                .store
                .read(move |conn| reads::thread_attachment_ids(conn, &id, true))
                .await?
                .into_iter()
                .collect()
        } else {
            HashSet::new()
        };
        let unused: Vec<String> = attachment_ids
            .iter()
            .filter(|id| !referenced.contains(*id))
            .cloned()
            .collect();
        self.inner.host.cleanup_attachments(&unused).await?;
        Ok(())
    }
}
