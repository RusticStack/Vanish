//! An agent that went on by itself after background work (`ProviderContinuationService.ts`):
//! its request becomes a stored queued run at once, so nothing waits only in memory.

use serde_json::json;
use tokio::sync::mpsc::UnboundedReceiver;
use vanish_contracts::ProviderDriverKind;

use super::Reactors;
use crate::model::{ContinuationRequest, Error, IdRequest};

const DEFAULT_TEXT: &str = "Background task completed.";

/// What sessions ask for; `None` before the first run of the reactors and after the last session.
pub(super) type Requests = Option<UnboundedReceiver<(ProviderDriverKind, ContinuationRequest)>>;

/// The next request; never resolves once there can be no more.
pub(super) async fn next(
    requests: &mut Requests,
) -> (ProviderDriverKind, ContinuationRequest) {
    if let Some(receiver) = requests {
        if let Some(request) = receiver.recv().await {
            return request;
        }
        *requests = None;
    }
    std::future::pending().await
}

impl Reactors {
    pub(super) async fn continuation(
        &self,
        driver: ProviderDriverKind,
        request: ContinuationRequest,
    ) -> Result<(), Error> {
        let sent = self.dispatch_continuation(&driver, &request).await;
        if !matches!(sent, Ok(true)) {
            // No run will start for it: the session drops what it holds and may ask again.
            self.sessions
                .release_continuation(&request.thread_id, &request.provider_thread_id)
                .await;
        }
        sent.map(|_| ())
    }

    /// Whether a run was queued.
    async fn dispatch_continuation(
        &self,
        driver: &ProviderDriverKind,
        request: &ContinuationRequest,
    ) -> Result<bool, Error> {
        let thread_id = request.thread_id.clone();
        let (open, messages) = self
            .view(move |view| {
                let open = view.thread(&thread_id)?.is_some_and(|thread| {
                    thread.archived_at.is_none() && thread.deleted_at.is_none()
                });
                let count: i64 = view.conn().query_row(
                    "SELECT COUNT(*) FROM messages WHERE thread_id = ?1",
                    [thread_id.as_str()],
                    |row| row.get(0),
                )?;
                Ok((open, count))
            })
            .await?;
        if !open {
            return Ok(false);
        }
        let message_id = self.env.ids.allocate(IdRequest::Message {
            thread_id: &request.thread_id,
            ordinal: u64::try_from(messages).unwrap_or(0) + 1,
        });
        let notification = match &request.notification {
            Some(notification) => json!(notification),
            None => json!({
                "source": { "kind": "background_task" },
                "outcome": "updated",
                "summary": "Background activity updated",
            }),
        };
        // Only a buffered wake is "provider": Claude would drain an empty buffer instead of
        // reading the text of the other kind.
        let source = if driver.as_str() == "codex" {
            "server"
        } else {
            "provider"
        };
        self.client(json!({
            "type": "message.dispatch",
            "commandId": format!("provider-continuation:{message_id}"),
            "threadId": request.thread_id,
            "messageId": message_id,
            "text": request.detail.as_deref().unwrap_or(DEFAULT_TEXT),
            "notification": notification,
            "attachments": [],
            "dispatchMode": { "type": "queue_after_active" },
            "createdBy": "agent",
            "creationSource": source,
        }))
        .await?;
        Ok(true)
    }
}
