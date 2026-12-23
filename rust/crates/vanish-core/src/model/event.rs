//! Domain events: the shared way to build one and to read what every variant has.

use vanish_contracts::{
    DateTimeUtc, EventId, NodeId, OrchestrationV2AppThread, OrchestrationV2Checkpoint,
    OrchestrationV2CheckpointRollbackRequest, OrchestrationV2CheckpointScope,
    OrchestrationV2ContextHandoff, OrchestrationV2ContextTransfer,
    OrchestrationV2ConversationMessage, OrchestrationV2DomainEventCheckpointCaptured,
    OrchestrationV2DomainEventCheckpointRollbackRequested,
    OrchestrationV2DomainEventCheckpointScopeCreated,
    OrchestrationV2DomainEventContextHandoffUpdated,
    OrchestrationV2DomainEventContextTransferCreated,
    OrchestrationV2DomainEventContextTransferUpdated, OrchestrationV2DomainEventMessageUpdated,
    OrchestrationV2DomainEventNodeUpdated, OrchestrationV2DomainEventPlanUpdated,
    OrchestrationV2DomainEventProviderSessionAttached,
    OrchestrationV2DomainEventProviderSessionAttachedType,
    OrchestrationV2DomainEventProviderSessionDetached,
    OrchestrationV2DomainEventProviderThreadUpdated, OrchestrationV2DomainEventProviderTurnUpdated,
    OrchestrationV2DomainEventRunAttemptCreated, OrchestrationV2DomainEventRunAttemptUpdated,
    OrchestrationV2DomainEventRunBackgroundWorkCancelled, OrchestrationV2DomainEventRunCreated,
    OrchestrationV2DomainEventRunOutputSubmitted, OrchestrationV2DomainEventRunUpdated,
    OrchestrationV2DomainEventRuntimeRequestUpdated, OrchestrationV2DomainEventSubagentUpdated,
    OrchestrationV2DomainEventThreadArchived, OrchestrationV2DomainEventThreadArchivedType,
    OrchestrationV2DomainEventThreadCreated,
    OrchestrationV2DomainEventThreadPullRequestLinkUpdated,
    OrchestrationV2DomainEventThreadVisitRecorded, OrchestrationV2DomainEventTurnItemUpdated,
    OrchestrationV2ExecutionNode, OrchestrationV2PlanArtifact, OrchestrationV2ProviderSession,
    OrchestrationV2ProviderSessionDetached, OrchestrationV2ProviderThread,
    OrchestrationV2ProviderTurn, OrchestrationV2Run, OrchestrationV2RunAttempt,
    OrchestrationV2RunBackgroundWorkCancelled, OrchestrationV2RunOutputSubmitted,
    OrchestrationV2RuntimeRequest, OrchestrationV2Subagent, OrchestrationV2ThreadVisit,
    OrchestrationV2TurnItem, ProviderDriverKind, ProviderInstanceId, RawEventId, RunId, ThreadId,
    ThreadPullRequestLink, lit,
};

pub use vanish_contracts::{
    OrchestrationV2DomainEvent as DomainEvent, OrchestrationV2StoredEvent as StoredEvent,
};

/// What every event carries besides its payload.
#[derive(Debug, Clone, PartialEq)]
pub struct EventMeta {
    pub id: EventId,
    pub thread_id: ThreadId,
    pub run_id: Option<RunId>,
    pub node_id: Option<NodeId>,
    pub driver: Option<ProviderDriverKind>,
    pub provider_instance_id: Option<ProviderInstanceId>,
    pub raw_event_id: Option<RawEventId>,
    /// Written as `cleanup: true`; absent otherwise.
    pub cleanup: bool,
    pub occurred_at: DateTimeUtc,
}

impl EventMeta {
    #[must_use]
    pub fn new(id: EventId, thread_id: ThreadId, occurred_at: DateTimeUtc) -> Self {
        Self {
            id,
            thread_id,
            run_id: None,
            node_id: None,
            driver: None,
            provider_instance_id: None,
            raw_event_id: None,
            cleanup: false,
            occurred_at,
        }
    }
}

/// The type and payload of an event.
#[derive(Debug, Clone, PartialEq)]
pub enum EventBody {
    /// Every event whose payload is the whole thread, except `thread.created`.
    Thread(
        OrchestrationV2DomainEventThreadArchivedType,
        Box<OrchestrationV2AppThread>,
    ),
    /// `provider-session.attached` or `provider-session.updated`.
    ProviderSession(
        OrchestrationV2DomainEventProviderSessionAttachedType,
        Box<OrchestrationV2ProviderSession>,
    ),
    ThreadCreated(Box<OrchestrationV2AppThread>),
    ThreadPullRequestLinkUpdated(Box<ThreadPullRequestLink>),
    ThreadVisitRecorded(Box<OrchestrationV2ThreadVisit>),
    RunCreated(Box<OrchestrationV2Run>),
    RunUpdated(Box<OrchestrationV2Run>),
    RunBackgroundWorkCancelled(Box<OrchestrationV2RunBackgroundWorkCancelled>),
    RunOutputSubmitted(Box<OrchestrationV2RunOutputSubmitted>),
    RunAttemptCreated(Box<OrchestrationV2RunAttempt>),
    RunAttemptUpdated(Box<OrchestrationV2RunAttempt>),
    NodeUpdated(Box<OrchestrationV2ExecutionNode>),
    SubagentUpdated(Box<OrchestrationV2Subagent>),
    ProviderSessionDetached(Box<OrchestrationV2ProviderSessionDetached>),
    ProviderThreadUpdated(Box<OrchestrationV2ProviderThread>),
    ProviderTurnUpdated(Box<OrchestrationV2ProviderTurn>),
    RuntimeRequestUpdated(Box<OrchestrationV2RuntimeRequest>),
    MessageUpdated(Box<OrchestrationV2ConversationMessage>),
    TurnItemUpdated(Box<OrchestrationV2TurnItem>),
    PlanUpdated(Box<OrchestrationV2PlanArtifact>),
    CheckpointScopeCreated(Box<OrchestrationV2CheckpointScope>),
    CheckpointCaptured(Box<OrchestrationV2Checkpoint>),
    CheckpointRollbackRequested(Box<OrchestrationV2CheckpointRollbackRequest>),
    ContextHandoffUpdated(Box<OrchestrationV2ContextHandoff>),
    ContextTransferCreated(Box<OrchestrationV2ContextTransfer>),
    ContextTransferUpdated(Box<OrchestrationV2ContextTransfer>),
}

macro_rules! build {
    ($meta:ident, $variant:ident, $event:ident, $type:expr, $payload:expr) => {
        DomainEvent::$variant(Box::new($event {
            id: $meta.id,
            thread_id: $meta.thread_id,
            run_id: $meta.run_id,
            node_id: $meta.node_id,
            driver: $meta.driver,
            provider_instance_id: $meta.provider_instance_id,
            raw_event_id: $meta.raw_event_id,
            cleanup: $meta.cleanup.then(Default::default),
            occurred_at: $meta.occurred_at,
            r#type: $type,
            payload: $payload,
        }))
    };
}

impl EventMeta {
    #[must_use]
    pub fn event(self, body: EventBody) -> DomainEvent {
        let meta = self;
        match body {
            EventBody::Thread(kind, payload) => build!(
                meta,
                ThreadArchived,
                OrchestrationV2DomainEventThreadArchived,
                kind,
                *payload
            ),
            EventBody::ProviderSession(kind, payload) => build!(
                meta,
                ProviderSessionAttached,
                OrchestrationV2DomainEventProviderSessionAttached,
                kind,
                *payload
            ),
            EventBody::ThreadCreated(payload) => build!(
                meta,
                ThreadCreated,
                OrchestrationV2DomainEventThreadCreated,
                lit::ThreadCreated,
                *payload
            ),
            EventBody::ThreadPullRequestLinkUpdated(payload) => build!(
                meta,
                ThreadPullRequestLinkUpdated,
                OrchestrationV2DomainEventThreadPullRequestLinkUpdated,
                lit::ThreadPullRequestLinkUpdated,
                *payload
            ),
            EventBody::ThreadVisitRecorded(payload) => build!(
                meta,
                ThreadVisitRecorded,
                OrchestrationV2DomainEventThreadVisitRecorded,
                lit::ThreadVisitRecorded,
                *payload
            ),
            EventBody::RunCreated(payload) => build!(
                meta,
                RunCreated,
                OrchestrationV2DomainEventRunCreated,
                lit::RunCreated,
                *payload
            ),
            EventBody::RunUpdated(payload) => build!(
                meta,
                RunUpdated,
                OrchestrationV2DomainEventRunUpdated,
                lit::RunUpdated,
                *payload
            ),
            EventBody::RunBackgroundWorkCancelled(payload) => build!(
                meta,
                RunBackgroundWorkCancelled,
                OrchestrationV2DomainEventRunBackgroundWorkCancelled,
                lit::RunBackgroundWorkCancelled,
                *payload
            ),
            EventBody::RunOutputSubmitted(payload) => build!(
                meta,
                RunOutputSubmitted,
                OrchestrationV2DomainEventRunOutputSubmitted,
                lit::RunOutputSubmitted,
                *payload
            ),
            EventBody::RunAttemptCreated(payload) => build!(
                meta,
                RunAttemptCreated,
                OrchestrationV2DomainEventRunAttemptCreated,
                lit::RunAttemptCreated,
                *payload
            ),
            EventBody::RunAttemptUpdated(payload) => build!(
                meta,
                RunAttemptUpdated,
                OrchestrationV2DomainEventRunAttemptUpdated,
                lit::RunAttemptUpdated,
                *payload
            ),
            EventBody::NodeUpdated(payload) => build!(
                meta,
                NodeUpdated,
                OrchestrationV2DomainEventNodeUpdated,
                lit::NodeUpdated,
                *payload
            ),
            EventBody::SubagentUpdated(payload) => build!(
                meta,
                SubagentUpdated,
                OrchestrationV2DomainEventSubagentUpdated,
                lit::SubagentUpdated,
                *payload
            ),
            EventBody::ProviderSessionDetached(payload) => build!(
                meta,
                ProviderSessionDetached,
                OrchestrationV2DomainEventProviderSessionDetached,
                lit::ProviderSessionDetached,
                *payload
            ),
            EventBody::ProviderThreadUpdated(payload) => build!(
                meta,
                ProviderThreadUpdated,
                OrchestrationV2DomainEventProviderThreadUpdated,
                lit::ProviderThreadUpdated,
                *payload
            ),
            EventBody::ProviderTurnUpdated(payload) => build!(
                meta,
                ProviderTurnUpdated,
                OrchestrationV2DomainEventProviderTurnUpdated,
                lit::ProviderTurnUpdated,
                *payload
            ),
            EventBody::RuntimeRequestUpdated(payload) => build!(
                meta,
                RuntimeRequestUpdated,
                OrchestrationV2DomainEventRuntimeRequestUpdated,
                lit::RuntimeRequestUpdated,
                *payload
            ),
            EventBody::MessageUpdated(payload) => build!(
                meta,
                MessageUpdated,
                OrchestrationV2DomainEventMessageUpdated,
                lit::MessageUpdated,
                *payload
            ),
            EventBody::TurnItemUpdated(payload) => build!(
                meta,
                TurnItemUpdated,
                OrchestrationV2DomainEventTurnItemUpdated,
                lit::TurnItemUpdated,
                *payload
            ),
            EventBody::PlanUpdated(payload) => build!(
                meta,
                PlanUpdated,
                OrchestrationV2DomainEventPlanUpdated,
                lit::PlanUpdated,
                *payload
            ),
            EventBody::CheckpointScopeCreated(payload) => build!(
                meta,
                CheckpointScopeCreated,
                OrchestrationV2DomainEventCheckpointScopeCreated,
                lit::CheckpointScopeCreated,
                *payload
            ),
            EventBody::CheckpointCaptured(payload) => build!(
                meta,
                CheckpointCaptured,
                OrchestrationV2DomainEventCheckpointCaptured,
                lit::CheckpointCaptured,
                *payload
            ),
            EventBody::CheckpointRollbackRequested(payload) => build!(
                meta,
                CheckpointRollbackRequested,
                OrchestrationV2DomainEventCheckpointRollbackRequested,
                lit::CheckpointRollbackRequested,
                *payload
            ),
            EventBody::ContextHandoffUpdated(payload) => build!(
                meta,
                ContextHandoffUpdated,
                OrchestrationV2DomainEventContextHandoffUpdated,
                lit::ContextHandoffUpdated,
                *payload
            ),
            EventBody::ContextTransferCreated(payload) => build!(
                meta,
                ContextTransferCreated,
                OrchestrationV2DomainEventContextTransferCreated,
                lit::ContextTransferCreated,
                *payload
            ),
            EventBody::ContextTransferUpdated(payload) => build!(
                meta,
                ContextTransferUpdated,
                OrchestrationV2DomainEventContextTransferUpdated,
                lit::ContextTransferUpdated,
                *payload
            ),
        }
    }
}

macro_rules! common {
    ($event:expr, $inner:ident => $body:expr) => {
        match $event {
            DomainEvent::ThreadCreated($inner) => $body,
            DomainEvent::ThreadArchived($inner) => $body,
            DomainEvent::ThreadPullRequestLinkUpdated($inner) => $body,
            DomainEvent::ThreadVisitRecorded($inner) => $body,
            DomainEvent::RunCreated($inner) => $body,
            DomainEvent::RunUpdated($inner) => $body,
            DomainEvent::RunBackgroundWorkCancelled($inner) => $body,
            DomainEvent::RunOutputSubmitted($inner) => $body,
            DomainEvent::RunAttemptCreated($inner) => $body,
            DomainEvent::RunAttemptUpdated($inner) => $body,
            DomainEvent::NodeUpdated($inner) => $body,
            DomainEvent::SubagentUpdated($inner) => $body,
            DomainEvent::ProviderSessionDetached($inner) => $body,
            DomainEvent::ProviderThreadUpdated($inner) => $body,
            DomainEvent::ProviderTurnUpdated($inner) => $body,
            DomainEvent::RuntimeRequestUpdated($inner) => $body,
            DomainEvent::MessageUpdated($inner) => $body,
            DomainEvent::TurnItemUpdated($inner) => $body,
            DomainEvent::PlanUpdated($inner) => $body,
            DomainEvent::CheckpointScopeCreated($inner) => $body,
            DomainEvent::CheckpointCaptured($inner) => $body,
            DomainEvent::CheckpointRollbackRequested($inner) => $body,
            DomainEvent::ContextHandoffUpdated($inner) => $body,
            DomainEvent::ContextTransferCreated($inner) => $body,
            DomainEvent::ContextTransferUpdated($inner) => $body,
            DomainEvent::ProviderSessionAttached($inner) => $body,
        }
    };
}

/// Reads the shared fields of any event.
pub trait EventExt {
    fn event_id(&self) -> &EventId;
    fn event_thread_id(&self) -> &ThreadId;
    fn occurred_at(&self) -> DateTimeUtc;
    /// The `type` on the wire.
    fn event_type(&self) -> &'static str;
    /// Marks an event that only tidies up: it does not make its thread look newly active.
    fn mark_cleanup(&mut self);
}

impl EventExt for DomainEvent {
    fn event_id(&self) -> &EventId {
        common!(self, e => &e.id)
    }

    fn event_thread_id(&self) -> &ThreadId {
        common!(self, e => &e.thread_id)
    }

    fn occurred_at(&self) -> DateTimeUtc {
        common!(self, e => e.occurred_at)
    }

    fn mark_cleanup(&mut self) {
        common!(self, e => e.cleanup = Some(lit::True));
    }

    fn event_type(&self) -> &'static str {
        match self {
            DomainEvent::ThreadArchived(e) => e.r#type.as_str(),
            DomainEvent::ProviderSessionAttached(e) => e.r#type.as_str(),
            DomainEvent::ThreadCreated(_) => "thread.created",
            DomainEvent::ThreadPullRequestLinkUpdated(_) => "thread.pull-request-link-updated",
            DomainEvent::ThreadVisitRecorded(_) => "thread.visit-recorded",
            DomainEvent::RunCreated(_) => "run.created",
            DomainEvent::RunUpdated(_) => "run.updated",
            DomainEvent::RunBackgroundWorkCancelled(_) => "run.background-work-cancelled",
            DomainEvent::RunOutputSubmitted(_) => "run.output-submitted",
            DomainEvent::RunAttemptCreated(_) => "run-attempt.created",
            DomainEvent::RunAttemptUpdated(_) => "run-attempt.updated",
            DomainEvent::NodeUpdated(_) => "node.updated",
            DomainEvent::SubagentUpdated(_) => "subagent.updated",
            DomainEvent::ProviderSessionDetached(_) => "provider-session.detached",
            DomainEvent::ProviderThreadUpdated(_) => "provider-thread.updated",
            DomainEvent::ProviderTurnUpdated(_) => "provider-turn.updated",
            DomainEvent::RuntimeRequestUpdated(_) => "runtime-request.updated",
            DomainEvent::MessageUpdated(_) => "message.updated",
            DomainEvent::TurnItemUpdated(_) => "turn-item.updated",
            DomainEvent::PlanUpdated(_) => "plan.updated",
            DomainEvent::CheckpointScopeCreated(_) => "checkpoint-scope.created",
            DomainEvent::CheckpointCaptured(_) => "checkpoint.captured",
            DomainEvent::CheckpointRollbackRequested(_) => "checkpoint.rollback-requested",
            DomainEvent::ContextHandoffUpdated(_) => "context-handoff.updated",
            DomainEvent::ContextTransferCreated(_) => "context-transfer.created",
            DomainEvent::ContextTransferUpdated(_) => "context-transfer.updated",
        }
    }
}
