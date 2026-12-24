//! Waits for the user's answer to a card that asks for a secret.

use std::time::Duration;

use tokio::time::Instant;
use vanish_contracts::{
    NodeId, OrchestrationV2DomainEventThreadArchivedType as ThreadEvent,
    OrchestrationV2SecretRequestStatus as SecretStatus, OrchestrationV2TurnItem, RunId, ThreadId,
    TurnItemId,
};
use vanish_db::rusqlite::Connection;

use super::wait::next_change;
use super::{ThreadError, Threads};
use crate::decide::View;
use crate::decide::task_result::is_terminal_run;
use crate::model::{DomainEvent, Error, EventExt as _, Publication};
use crate::store::reads;

/// How long a message that closed the card may take to reach the program before the answer does.
const STEER_WAIT: Duration = Duration::from_millis(500);

/// A card and the attempt that asked with it.
#[derive(Debug, Clone)]
pub struct SecretCard {
    pub thread_id: ThreadId,
    pub run_id: RunId,
    pub node_id: NodeId,
    pub item_id: TurnItemId,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretAnswer {
    /// Saved, declined or cancelled.
    Answered(SecretStatus),
    /// Its run ended or started over: nobody can use an answer.
    Orphaned,
}

struct State {
    status: Option<SecretStatus>,
    /// The attempt that asked still works.
    working: bool,
}

fn state(conn: &Connection, card: &SecretCard) -> Result<State, Error> {
    let status = match reads::turn_item(conn, &card.item_id)? {
        Some(OrchestrationV2TurnItem::SecretRequest(item)) => Some(item.secret_status),
        _ => None,
    };
    let run = View::new(conn).run(&card.thread_id, &card.run_id)?;
    Ok(State {
        status,
        working: run.is_some_and(|run| {
            !is_terminal_run(run.status) && run.root_node_id.as_ref() == Some(&card.node_id)
        }),
    })
}

fn concerns(publication: &Publication, card: &SecretCard) -> bool {
    publication
        .events
        .iter()
        .map(|stored| &stored.event)
        .filter(|event| *event.event_thread_id() == card.thread_id)
        .any(|event| match event {
            DomainEvent::RunUpdated(event) => event.payload.id == card.run_id,
            DomainEvent::TurnItemUpdated(event) => {
                matches!(&event.payload, OrchestrationV2TurnItem::SecretRequest(item)
                    if item.id == card.item_id)
            }
            DomainEvent::ThreadArchived(event) => event.r#type == ThreadEvent::ThreadDeleted,
            _ => false,
        })
}

impl Threads {
    /// Waits without polling; `None` when the time ran out. Dropping the future ends the wait
    /// and leaves the card open.
    pub async fn secret_answer(
        &self,
        card: &SecretCard,
        timeout: Duration,
    ) -> Result<Option<SecretAnswer>, ThreadError> {
        let store = &self.env.store;
        let deadline = Instant::now() + timeout;
        let mut published = store.subscribe();
        loop {
            let read = card.clone();
            let now = store.read(move |conn| state(conn, &read)).await?;
            if let Some(status) = now.status.filter(|status| *status != SecretStatus::Pending) {
                if status == SecretStatus::Cancelled && now.working {
                    // A message the user sent instead closed it: that one is read first.
                    let _ = tokio::time::timeout(STEER_WAIT, self.steers_settled(card)).await;
                }
                return Ok(Some(SecretAnswer::Answered(status)));
            }
            if !now.working {
                return Ok(Some(SecretAnswer::Orphaned));
            }
            tokio::select! {
                changed = next_change(&mut published, |publication| concerns(publication, card)) => {
                    changed?;
                }
                () = tokio::time::sleep_until(deadline) => return Ok(None),
            }
        }
    }

    /// What became of the card so far.
    pub async fn secret_status(
        &self,
        card: &SecretCard,
    ) -> Result<Option<SecretStatus>, ThreadError> {
        let card = card.clone();
        let read = self.env.store.read(move |conn| state(conn, &card));
        Ok(read.await?.status)
    }

    async fn steers_settled(&self, card: &SecretCard) -> Result<(), Error> {
        let store = &self.env.store;
        let thread_id = card.thread_id.clone();
        let steers = store
            .read(move |conn| reads::unsettled_steer_ids(conn, &thread_id, None))
            .await?;
        for steer in steers {
            store.effect_settled(&steer).await?;
        }
        Ok(())
    }
}
