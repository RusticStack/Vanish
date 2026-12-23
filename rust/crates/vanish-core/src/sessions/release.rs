//! What a released session leaves on record (`writeReleaseRecords`): its status, the requests
//! nobody can answer any more and, where background work ends with the process, that work.
//! The caller holds the session's open lock, so no replacement reports in between.

use std::time::Duration;

use vanish_contracts::{
    DateTimeUtc, OrchestrationV2DomainEventProviderSessionAttachedType,
    OrchestrationV2ExecutionNodeStatus,
    OrchestrationV2PendingRuntimeRequestSummaryKind, OrchestrationV2ProviderSession,
    OrchestrationV2ProviderSessionDetached, OrchestrationV2ProviderSessionStatus,
    OrchestrationV2ProviderThread, OrchestrationV2RuntimeRequestResponseCapability,
    OrchestrationV2RuntimeRequestResponseCapabilityNotResumable,
    OrchestrationV2RuntimeRequestStatus, OrchestrationV2SubagentOrigin, OrchestrationV2TurnItem,
    OrchestrationV2TurnItemStatus, ThreadId, lit,
};

use super::bridge;
use super::ingest::Ingest;
use super::orphans::{self, Ended, Records, event_id};
use super::run::{end_item, item_status};
use crate::model::{DomainEvent, Error, EventBody, EventMeta, Write};
use crate::store::{Store, Tx, reads};

const RETRY_FIRST: Duration = Duration::from_secs(1);
const RETRY_LAST: Duration = Duration::from_secs(30);

/// Why a session closes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Reason {
    IdleTimeout,
    RuntimeError,
    ManualShutdown,
    ServerShutdown,
}

impl Reason {
    pub fn text(self) -> &'static str {
        match self {
            Self::IdleTimeout => "idle_timeout",
            Self::RuntimeError => "runtime_error",
            Self::ManualShutdown => "manual_shutdown",
            Self::ServerShutdown => "server_shutdown",
        }
    }
}

/// A session that has just closed.
pub(super) struct Released {
    pub thread_id: ThreadId,
    pub record: Box<OrchestrationV2ProviderSession>,
    pub reason: Reason,
    pub detail: Option<String>,
    pub released_at: DateTimeUtc,
    /// Background work of the session ends with its process.
    pub ends_with_process: bool,
    /// The thread was taken off the session.
    pub detached: bool,
    /// Other threads go on using the session.
    pub others_live: bool,
}

pub(super) async fn write_records(store: &Store, ingest: &Ingest, released: Released) {
    let session_id = released.record.id.clone();
    let released = std::sync::Arc::new(released);
    for part in [session_events, request_events, background_events] {
        let mut delay = RETRY_FIRST;
        loop {
            let (ingest, released) = (ingest.clone(), released.clone());
            let Err(error) = store
                .transact(move |tx| part(tx, &ingest, &released))
                .await
            else {
                break;
            };
            tracing::warn!(
                session = %session_id,
                %error,
                "failed to record a released provider session"
            );
            if delay > RETRY_LAST {
                break;
            }
            tokio::time::sleep(delay).await;
            delay *= 2;
        }
    }
}

fn meta(
    ingest: &Ingest,
    thread_id: &ThreadId,
    released: &Released,
    at: DateTimeUtc,
) -> Result<EventMeta, Error> {
    let mut meta = EventMeta::new(event_id(ingest.ids.as_ref())?, thread_id.clone(), at);
    meta.driver = Some(released.record.driver.clone());
    Ok(meta)
}

fn write(tx: &mut Tx<'_>, events: Vec<DomainEvent>) -> Result<(), Error> {
    if !events.is_empty() {
        tx.write(Write {
            events,
            ..Write::default()
        })?;
    }
    Ok(())
}

fn session_events(tx: &mut Tx<'_>, ingest: &Ingest, released: &Released) -> Result<(), Error> {
    let now = ingest.clock.now();
    let mut events = Vec::new();
    let session_meta = || -> Result<EventMeta, Error> {
        let mut meta = meta(ingest, &released.thread_id, released, now)?;
        meta.provider_instance_id = Some(released.record.provider_instance_id.clone());
        Ok(meta)
    };
    // The session keeps one status however many threads use it.
    if !released.others_live {
        let mut record = released.record.as_ref().clone();
        record.startup_phase = None;
        record.startup_phase_thread_id = None;
        record.status = if released.reason == Reason::RuntimeError {
            OrchestrationV2ProviderSessionStatus::Error
        } else {
            OrchestrationV2ProviderSessionStatus::Stopped
        };
        record.updated_at = now;
        record.last_error = (released.reason == Reason::RuntimeError).then(|| {
            released
                .detail
                .clone()
                .unwrap_or_else(|| "Provider runtime failed.".to_owned())
        });
        events.push(session_meta()?.event(EventBody::ProviderSession(
            OrchestrationV2DomainEventProviderSessionAttachedType::ProviderSessionUpdated,
            Box::new(record),
        )));
    }
    if released.detached {
        events.push(session_meta()?.event(EventBody::ProviderSessionDetached(Box::new(
            OrchestrationV2ProviderSessionDetached {
                provider_session_id: released.record.id.clone(),
                detached_at: now,
                reason: None,
            },
        ))));
    }
    write(tx, events)
}

/// Requests only the closed process could have been answered on.
fn request_events(tx: &mut Tx<'_>, ingest: &Ingest, released: &Released) -> Result<(), Error> {
    let now = ingest.clock.now();
    let status = match released.reason {
        Reason::ManualShutdown | Reason::ServerShutdown => {
            OrchestrationV2RuntimeRequestStatus::Cancelled
        }
        Reason::IdleTimeout | Reason::RuntimeError => OrchestrationV2RuntimeRequestStatus::Expired,
    };
    let failed = released.reason == Reason::RuntimeError;
    let why = if failed {
        "Provider session failed before this runtime request was resolved."
    } else {
        "Provider session was closed before this runtime request was resolved."
    };
    let conn = tx.conn();
    let mut events = Vec::new();
    let mut open_items = None;
    for mut request in reads::pending_runtime_requests(conn, &released.thread_id)? {
        let ours = matches!(
            &request.response_capability,
            OrchestrationV2RuntimeRequestResponseCapability::Live(live)
                if live.provider_session_id == released.record.id
        );
        // Restart recovery decides which questions survive their lost callback.
        let kept = released.reason == Reason::ServerShutdown
            && request.kind == OrchestrationV2PendingRuntimeRequestSummaryKind::UserInput;
        if request.status != OrchestrationV2RuntimeRequestStatus::Pending
            || !ours
            || request.created_at > released.released_at
            || kept
        {
            continue;
        }
        let node_id = request.node_id.clone();
        request.status = status.clone();
        request.response_capability =
            OrchestrationV2RuntimeRequestResponseCapability::NotResumable(
                OrchestrationV2RuntimeRequestResponseCapabilityNotResumable {
                    r#type: lit::NotResumable,
                    reason: why.to_owned(),
                },
            );
        request.resolved_at = Some(now);
        let request_id = request.id.clone();
        let mut request_meta = meta(ingest, &released.thread_id, released, now)?;
        request_meta.node_id = Some(node_id.clone());
        events.push(request_meta.event(EventBody::RuntimeRequestUpdated(Box::new(request))));
        if let Some(mut node) = reads::node(conn, &node_id)? {
            node.status = if failed {
                OrchestrationV2ExecutionNodeStatus::Failed
            } else {
                OrchestrationV2ExecutionNodeStatus::Cancelled
            };
            node.completed_at = Some(now);
            let mut node_meta = meta(ingest, &released.thread_id, released, now)?;
            node_meta.node_id = Some(node.id.clone());
            node_meta.run_id = node.run_id.clone();
            events.push(node_meta.event(EventBody::NodeUpdated(Box::new(node))));
        }
        let items = match &open_items {
            Some(items) => items,
            None => open_items.insert(reads::open_turn_items(conn, &released.thread_id)?),
        };
        let asked = items.iter().find(|item| match item {
            OrchestrationV2TurnItem::ApprovalRequest(item) => item.request_id == request_id,
            OrchestrationV2TurnItem::UserInputRequest(item) => item.request_id == request_id,
            _ => false,
        });
        if let Some(item) = asked {
            let mut item = item.clone();
            let ending = if failed {
                OrchestrationV2TurnItemStatus::Failed
            } else {
                OrchestrationV2TurnItemStatus::Cancelled
            };
            end_item(&mut item, ending, now, now);
            events.push(item_event(ingest, released, item, now)?);
        }
    }
    write(tx, events)
}

fn item_event(
    ingest: &Ingest,
    released: &Released,
    item: OrchestrationV2TurnItem,
    now: DateTimeUtc,
) -> Result<DomainEvent, Error> {
    let (thread_id, run_id, node_id) = bridge::item_scope(&item);
    let mut meta = meta(ingest, thread_id, released, now)?;
    meta.run_id = run_id.cloned();
    meta.node_id = node_id.cloned();
    Ok(meta.event(EventBody::TurnItemUpdated(Box::new(item))))
}

/// A dead process cannot report how its tasks, tool calls and subagents ended.
fn background_events(tx: &mut Tx<'_>, ingest: &Ingest, released: &Released) -> Result<(), Error> {
    if released.reason == Reason::ServerShutdown || !released.ends_with_process {
        return Ok(());
    }
    let now = ingest.clock.now();
    let conn = tx.conn();
    let session_threads: Vec<OrchestrationV2ProviderThread> =
        reads::provider_threads(conn, &released.thread_id)?
            .into_iter()
            .filter(|thread| thread.provider_session_id.as_ref() == Some(&released.record.id))
            .collect();
    if session_threads.is_empty() {
        return Ok(());
    }
    let open_items = reads::open_turn_items(conn, &released.thread_id)?;
    let mut events = Vec::new();
    for provider_thread in &session_threads {
        let of_thread = |item: &OrchestrationV2TurnItem| {
            item_provider_thread(item) == Some(&provider_thread.id)
        };
        if !provider_thread.pending_background_tasks.is_empty() {
            let mut next = provider_thread.clone();
            next.pending_background_tasks.clear();
            next.updated_at = now;
            let mut thread_meta = meta(ingest, &released.thread_id, released, now)?;
            thread_meta.driver = Some(next.driver.clone());
            thread_meta.provider_instance_id = Some(next.provider_instance_id.clone());
            events.push(thread_meta.event(EventBody::ProviderThreadUpdated(Box::new(next))));
        }
        // Items started after the release belong to a replacement session.
        for item in open_items.iter().filter(|item| {
            matches!(
                item,
                OrchestrationV2TurnItem::CommandExecution(_)
                    | OrchestrationV2TurnItem::DynamicTool(_)
            ) && of_thread(item)
                && item_started(item) <= released.released_at
                && bridge::is_active(item_status(item))
        }) {
            let (_, _, node_id) = bridge::item_scope(item);
            if let Some(node_id) = node_id
                && let Some(mut node) = reads::node(conn, node_id)?
                && is_active_node(node.status)
            {
                node.status = OrchestrationV2ExecutionNodeStatus::Interrupted;
                node.completed_at = Some(now);
                let mut node_meta = meta(ingest, &released.thread_id, released, now)?;
                node_meta.node_id = Some(node.id.clone());
                node_meta.run_id = node.run_id.clone();
                events.push(node_meta.event(EventBody::NodeUpdated(Box::new(node))));
            }
            let mut item = item.clone();
            end_item(&mut item, OrchestrationV2TurnItemStatus::Interrupted, now, now);
            events.push(item_event(ingest, released, item, now)?);
        }
        // Background native subagents often outlive their run, so nothing else ends them.
        for subagent in reads::subagents(conn, &released.thread_id)? {
            let parked = subagent.parked.is_some();
            let began = if parked {
                subagent.updated_at
            } else {
                subagent.started_at.unwrap_or(subagent.updated_at)
            };
            if subagent.origin != OrchestrationV2SubagentOrigin::ProviderNative
                || subagent.driver != released.record.driver
                || !(parked || bridge::is_active(subagent.status))
                || began > released.released_at
            {
                continue;
            }
            let item = open_items.iter().find(|item| {
                matches!(item, OrchestrationV2TurnItem::Subagent(item)
                    if item.subagent_id == subagent.id)
            });
            if item.is_some_and(|item| !of_thread(item)) {
                continue;
            }
            let node = reads::node(conn, &subagent.id)?;
            // A parked worker's item is idle; its node on the parent still names the owner.
            if parked
                && node
                    .as_ref()
                    .and_then(|node| node.provider_thread_id.as_ref())
                    != Some(&provider_thread.id)
            {
                continue;
            }
            let ended = Ended {
                status: OrchestrationV2TurnItemStatus::Interrupted,
                completed_at: now,
                now,
                emitted: &[],
            };
            let items: Vec<OrchestrationV2TurnItem> = item.cloned().into_iter().collect();
            let nodes: Vec<_> = node.into_iter().collect();
            events.extend(orphans::end_orphaned_native_subagent(
                ingest.ids.as_ref(),
                &Records {
                    subagents: std::slice::from_ref(&subagent),
                    nodes: &nodes,
                    turn_items: &items,
                    provider_turns: &[],
                },
                &subagent.id,
                None,
                ended,
            )?);
            if !parked && let Some(child) = &subagent.child_thread_id {
                let nodes = reads::nodes(conn, child)?;
                let items = reads::open_turn_items(conn, child)?;
                let turns = reads::provider_turns(conn, child)?;
                events.extend(orphans::end_runless_root_turns(
                    ingest.ids.as_ref(),
                    child,
                    &subagent.provider_instance_id,
                    &Records {
                        subagents: &[],
                        nodes: &nodes,
                        turn_items: &items,
                        provider_turns: &turns,
                    },
                    Ended {
                        emitted: &events,
                        ..ended
                    },
                )?);
            }
        }
    }
    write(tx, events)
}

fn is_active_node(status: OrchestrationV2ExecutionNodeStatus) -> bool {
    use OrchestrationV2ExecutionNodeStatus as Status;
    matches!(status, Status::Pending | Status::Running | Status::Waiting)
}

fn item_provider_thread(
    item: &OrchestrationV2TurnItem,
) -> Option<&vanish_contracts::ProviderThreadId> {
    super::run::item_provider_thread(item)
}

fn item_started(item: &OrchestrationV2TurnItem) -> DateTimeUtc {
    super::run::item_started(item)
}
