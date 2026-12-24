//! A provider that keeps retrying and never gets through (`ProviderRetryStall`): after the
//! announced delay and fifteen silent minutes the turn is interrupted, and its end is stored as
//! the failure the retry was about.

use std::time::Duration;

use tokio::time::Instant;
use vanish_contracts::{
    OrchestrationV2ProviderTurnStatus, OrchestrationV2TurnItem, OrchestrationV2TurnItemError,
    OrchestrationV2TurnItemStatus, ProviderTurnId, ThreadId,
};

use super::bridge;
use crate::model::{TerminalStatus, Update};

const SILENCE: Duration = Duration::from_secs(15 * 60);

struct Watch {
    thread_id: ThreadId,
    turn_id: ProviderTurnId,
    item: Box<OrchestrationV2TurnItemError>,
    due: Instant,
    /// The turn was interrupted for stalling.
    fired: bool,
}

#[derive(Default)]
pub(super) struct Stall {
    watch: Option<Watch>,
}

impl Stall {
    pub fn due(&self) -> Option<Instant> {
        self.watch
            .as_ref()
            .filter(|watch| !watch.fired)
            .map(|watch| watch.due)
    }

    /// The turn to interrupt, when its retry has stalled.
    pub fn fire(&mut self, now: Instant) -> Option<ProviderTurnId> {
        let watch = self
            .watch
            .as_mut()
            .filter(|watch| !watch.fired && watch.due <= now)?;
        watch.fired = true;
        Some(watch.turn_id.clone())
    }

    /// Watches `update` and rewrites the end of a stalled turn into its failure.
    pub fn track(&mut self, update: &mut Update, now: Instant) {
        if let Update::TurnItemUpdated { turn_item, .. } = update
            && let OrchestrationV2TurnItem::Error(item) = turn_item.as_ref()
            && item.status == OrchestrationV2TurnItemStatus::Running
            && let Some(retry) = &item.retry
            && let Some(turn_id) = &item.provider_turn_id
        {
            let delay = Duration::from_millis(retry.retry_delay_ms.unwrap_or_default());
            self.watch = Some(Watch {
                thread_id: item.thread_id.clone(),
                turn_id: turn_id.clone(),
                item: item.clone(),
                due: now + delay + SILENCE,
                fired: false,
            });
            return;
        }
        let Some(watch) = &self.watch else {
            return;
        };
        if !watch.fired {
            if thread_of(update) == Some(&watch.thread_id) {
                self.watch = None;
            }
            return;
        }
        match update {
            Update::ProviderTurnUpdated { provider_turn, .. }
                if provider_turn.id == watch.turn_id
                    && provider_turn.status == OrchestrationV2ProviderTurnStatus::Interrupted =>
            {
                provider_turn.status = OrchestrationV2ProviderTurnStatus::Failed;
            }
            Update::TurnTerminal(terminal) if terminal.provider_turn_id == watch.turn_id => {
                if matches!(
                    terminal.status,
                    TerminalStatus::Interrupted | TerminalStatus::Cancelled
                ) {
                    let item = &watch.item;
                    let mut failure = item.failure.clone();
                    failure.retryable = Some(false);
                    terminal.status = TerminalStatus::Failed;
                    terminal.failure = Some(Box::new(failure));
                    terminal.failure_item_id = Some(item.id.clone());
                    terminal.failure_item_ordinal = Some(item.ordinal);
                    terminal.retry = item.retry.clone().map(Box::new);
                    terminal.retry_started_at = item.started_at;
                }
                self.watch = None;
            }
            _ => {}
        }
    }
}

/// The app thread an update is about, when it names one.
fn thread_of(update: &Update) -> Option<&ThreadId> {
    match update {
        Update::AppThreadCreated { app_thread, .. } => Some(&app_thread.id),
        Update::NodeUpdated { node, .. } => Some(&node.thread_id),
        Update::SubagentUpdated { subagent, .. } => Some(&subagent.thread_id),
        Update::MessageUpdated { message, .. } => Some(&message.thread_id),
        Update::TurnItemUpdated { turn_item, .. } => Some(bridge::item_scope(turn_item).0),
        Update::PlanUpdated { plan, .. } => Some(bridge::plan_scope(plan).0),
        Update::ProviderThreadUpdated {
            provider_thread, ..
        } => provider_thread.app_thread_id.as_ref(),
        Update::ProviderTurnUpdated { thread_id, .. }
        | Update::RuntimeRequestUpdated { thread_id, .. } => thread_id.as_ref(),
        Update::CommandOutputDelta { thread_id, .. } => Some(thread_id),
        _ => None,
    }
}
