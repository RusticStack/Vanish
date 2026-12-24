//! The line in a chat that asks the user to sign in to a server.

use vanish_contracts::{
    EventId, OrchestrationV2RunStatus as RunStatus, OrchestrationV2TurnItem as Item,
    OrchestrationV2TurnItemStatus as ItemStatus, OrchestrationV2TurnItemSystemNotice,
    OrchestrationV2TurnItemSystemNoticeMcpSignIn, ThreadId, lit,
};
use vanish_core::decide::View;
use vanish_core::ids;
use vanish_core::model::{Error, EventBody, EventMeta, IdRequest, Write};

use crate::Mcp;

impl Mcp {
    /// Once in a turn, and never for a server whose notice the user turned off.
    pub(super) async fn ask_to_sign_in(&self, thread_id: &ThreadId, server: &str) {
        let dismissed = &self
            .threads
            .env()
            .settings
            .settings()
            .dismissed_mcp_sign_ins;
        if dismissed.iter().any(|name| name == server) {
            return;
        }
        let env = self.threads.env().clone();
        let (thread_id, server) = (thread_id.clone(), server.to_owned());
        let written = self.threads.env().store.transact(move |tx| {
            let runs = View::new(tx.conn()).live_runs(&thread_id)?;
            let run = runs.into_iter().rev().find(|run| {
                matches!(run.status, RunStatus::Running | RunStatus::Waiting)
                    && run.provider_thread_id.is_some()
            });
            let Some(run) = run else {
                return Ok(());
            };
            let id = ids::run_signal_turn_item(&run.id, &format!("mcp-gateway-sign-in:{server}"));
            if View::new(tx.conn()).turn_item(&id)?.is_some() {
                return Ok(());
            }
            let now = env.clock.now();
            let event = EventId::new(env.ids.allocate(IdRequest::Event)).map_err(|error| {
                Error::StoredRecord {
                    table: "event",
                    cause: error.to_string(),
                }
            })?;
            let mut meta = EventMeta::new(event, thread_id.clone(), now).run(&run.id);
            meta.node_id = run.root_node_id.clone();
            meta.provider_instance_id = Some(run.provider_instance_id.clone());
            let notice = Item::SystemNotice(Box::new(OrchestrationV2TurnItemSystemNotice {
                deferred_work: None,
                tool_non_execution_kind: None,
                tool_surface: None,
                tool_icon: None,
                tool_source: None,
                id,
                thread_id,
                run_id: Some(run.id),
                node_id: run.root_node_id,
                provider_thread_id: run.provider_thread_id,
                provider_turn_id: None,
                native_item_ref: None,
                parent_item_id: None,
                // The store gives it the next place in the chat.
                ordinal: 0,
                status: ItemStatus::Completed,
                title: Some(format!("MCP server {server} needs a sign-in")),
                started_at: Some(now),
                completed_at: Some(now),
                updated_at: now,
                r#type: lit::SystemNotice,
                message: format!("Sign in to {server} in Vanish for the agent to use it."),
                level: None,
                mcp_sign_in: Some(OrchestrationV2TurnItemSystemNoticeMcpSignIn {
                    server,
                    requested: None,
                }),
            }));
            tx.write(Write {
                events: vec![meta.event(EventBody::TurnItemUpdated(Box::new(notice)))],
                ..Write::default()
            })?;
            Ok(())
        });
        if let Err(error) = written.await {
            tracing::warn!(%error, "the chat could not be asked for a sign-in");
        }
    }
}
