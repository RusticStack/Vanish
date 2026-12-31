//! The end of a run, and the end of the work a lost process leaves behind. Everything it depends on
//! is read in the transaction that writes it, so a Stop that races it either wins or finds the run
//! settled.

use vanish_contracts::{
    CommandId, DateTimeUtc, EventId, NodeId, OrchestrationV2ContextHandoff,
    OrchestrationV2ExecutionNode, OrchestrationV2ExecutionNodeStatus,
    OrchestrationV2ProviderThread, OrchestrationV2ProviderThreadStatus,
    OrchestrationV2ProviderTurn, OrchestrationV2Run, OrchestrationV2RunAttemptStatus,
    OrchestrationV2RunStatus, OrchestrationV2TurnItem, OrchestrationV2TurnItemRunInterruptRequest,
    OrchestrationV2TurnItemStatus, OrchestrationV2TurnItemSystemNoticeLevel, ProviderThreadId,
    RunId, ThreadId, TurnItemId,
};

use super::route::item_status;
use super::track::{Cut, Ended, OpenSubagents, end_item};
use crate::ids;
use crate::model::{
    DomainEvent, EffectCancellation, EffectRequest, EffectType, Error, EventBody, EventMeta,
    PendingEffect, StoredEvent, TerminalStatus, ThreadDisposition, TurnTerminal, Write,
};
use crate::sessions::bridge::{self, ItemBase, turn_item};
use crate::sessions::ingest::{Ingest, failure_item};
use crate::sessions::orphans::event_id;
use crate::store::{Tx, reads};

/// Ids the run's stop signals are stored under.
const STOP_REQUEST: &str = "interrupt-request";
const STOP_RESULT: &str = "interrupt-result";
const STOP_REASON: &str = "provider-stop-reason";
const STOPPED_BY_PROVIDER: &str = "Stopped by the provider";
const WORKTREE_HANDOFF_TOOL: &str = "vanish_worktree_handoff";

/// Which run ends.
#[derive(Debug, Clone)]
pub(super) struct Ref {
    pub thread_id: ThreadId,
    pub run_id: vanish_contracts::RunId,
    pub attempt_id: vanish_contracts::RunAttemptId,
    pub root_node_id: NodeId,
    pub provider_thread_id: ProviderThreadId,
    /// The thread's worktree when the run started.
    pub worktree_path: Option<String>,
}

pub(super) struct Ending {
    pub run: Ref,
    pub terminal: TurnTerminal,
    /// A real terminal acknowledges an interrupt and already stored any failure row.
    pub provider_reported: bool,
    pub open: OpenSubagents,
    /// The root turn's last snapshot, written with the run when we end it ourselves.
    pub abandoned_turn: Option<Box<OrchestrationV2ProviderTurn>>,
    /// Open root tool calls of a lost process; nothing else ends them.
    pub lost_tool_calls: Vec<OrchestrationV2TurnItem>,
    /// Handoffs whose context was part of a prompt, restored if it was dropped.
    pub inline_handoffs: Vec<OrchestrationV2ContextHandoff>,
    /// The provider thread as last seen, used when it is not stored.
    pub provider_thread: Option<Box<OrchestrationV2ProviderThread>>,
}

/// Builds events of one run.
struct Events<'a> {
    ingest: &'a Ingest,
    run: &'a Ref,
    instance_id: vanish_contracts::ProviderInstanceId,
    at: DateTimeUtc,
    events: Vec<DomainEvent>,
}

impl Events<'_> {
    fn id(&self) -> Result<EventId, Error> {
        event_id(self.ingest.ids.as_ref())
    }

    fn meta(&self) -> Result<EventMeta, Error> {
        let mut meta = EventMeta::new(self.id()?, self.run.thread_id.clone(), self.at);
        meta.run_id = Some(self.run.run_id.clone());
        meta.node_id = Some(self.run.root_node_id.clone());
        meta.provider_instance_id = Some(self.instance_id.clone());
        Ok(meta)
    }

    fn push(&mut self, body: EventBody) -> Result<(), Error> {
        let event = self.meta()?.event(body);
        self.events.push(event);
        Ok(())
    }

    fn item(&mut self, item: OrchestrationV2TurnItem) -> Result<(), Error> {
        self.push(EventBody::TurnItemUpdated(Box::new(item)))
    }

    /// An event of a record that may belong to a child thread.
    fn scoped(
        &mut self,
        thread_id: &ThreadId,
        node_id: Option<&NodeId>,
        run_id: Option<&RunId>,
        body: EventBody,
    ) -> Result<(), Error> {
        let mut meta = self.meta()?;
        meta.thread_id = thread_id.clone();
        meta.node_id = node_id.cloned();
        if let Some(run_id) = run_id {
            meta.run_id = Some(run_id.clone());
        }
        self.events.push(meta.event(body));
        Ok(())
    }

    fn ended(&mut self, ended: Ended) -> Result<(), Error> {
        match ended {
            Ended::Subagent(subagent) => {
                let (thread, node, driver) = (
                    subagent.thread_id.clone(),
                    subagent.id.clone(),
                    subagent.driver.clone(),
                );
                let mut meta = self.meta()?;
                meta.thread_id = thread;
                meta.node_id = Some(node);
                meta.driver = Some(driver);
                meta.provider_instance_id = Some(subagent.provider_instance_id.clone());
                self.events
                    .push(meta.event(EventBody::SubagentUpdated(subagent)));
                Ok(())
            }
            Ended::Node(node) => {
                let (thread, id, run) =
                    (node.thread_id.clone(), node.id.clone(), node.run_id.clone());
                self.scoped(
                    &thread,
                    Some(&id),
                    run.as_ref(),
                    EventBody::NodeUpdated(node),
                )
            }
            Ended::Item(item) => {
                let (thread, run, node) = bridge::item_scope(&item);
                let (thread, run, node) = (thread.clone(), run.cloned(), node.cloned());
                self.scoped(
                    &thread,
                    node.as_ref(),
                    run.as_ref(),
                    EventBody::TurnItemUpdated(item),
                )
            }
        }
    }
}

fn run_status(status: TerminalStatus) -> OrchestrationV2RunStatus {
    match status {
        TerminalStatus::Completed => OrchestrationV2RunStatus::Completed,
        TerminalStatus::Interrupted => OrchestrationV2RunStatus::Interrupted,
        TerminalStatus::Cancelled => OrchestrationV2RunStatus::Cancelled,
        TerminalStatus::Failed => OrchestrationV2RunStatus::Failed,
    }
}

fn attempt_status(status: TerminalStatus) -> OrchestrationV2RunAttemptStatus {
    match status {
        TerminalStatus::Completed => OrchestrationV2RunAttemptStatus::Completed,
        TerminalStatus::Interrupted => OrchestrationV2RunAttemptStatus::Interrupted,
        TerminalStatus::Cancelled => OrchestrationV2RunAttemptStatus::Cancelled,
        TerminalStatus::Failed => OrchestrationV2RunAttemptStatus::Failed,
    }
}

fn node_status(status: TerminalStatus) -> OrchestrationV2ExecutionNodeStatus {
    match status {
        TerminalStatus::Completed => OrchestrationV2ExecutionNodeStatus::Completed,
        TerminalStatus::Interrupted => OrchestrationV2ExecutionNodeStatus::Interrupted,
        TerminalStatus::Cancelled => OrchestrationV2ExecutionNodeStatus::Cancelled,
        TerminalStatus::Failed => OrchestrationV2ExecutionNodeStatus::Failed,
    }
}

fn cut(status: TerminalStatus) -> Option<Cut> {
    match status {
        TerminalStatus::Completed => None,
        TerminalStatus::Interrupted => Some(Cut::Interrupted),
        TerminalStatus::Cancelled => Some(Cut::Cancelled),
        TerminalStatus::Failed => Some(Cut::Failed),
    }
}

/// Child turns go on and report their own ends.
pub(super) fn child_turns_continue(terminal: &TurnTerminal) -> bool {
    terminal.status == TerminalStatus::Failed && terminal.child_turns_continue == Some(true)
}

/// Whether a Stop of the run is stored and not yet answered.
fn stop_requested(tx: &Tx<'_>, run_id: &RunId) -> Result<bool, Error> {
    let stored = |signal: &str| -> Result<bool, Error> {
        let id = ids::run_signal_turn_item(run_id, signal);
        Ok(reads::turn_item(tx.conn(), &id)?
            .is_some_and(|item| item_status(&item) != OrchestrationV2TurnItemStatus::Cancelled))
    };
    Ok(stored(STOP_REQUEST)? && !stored(STOP_RESULT)?)
}

fn stop_reason(tx: &Tx<'_>, run_id: &RunId) -> Result<Option<String>, Error> {
    let id = ids::run_signal_turn_item(run_id, STOP_REQUEST);
    Ok(match reads::turn_item(tx.conn(), &id)? {
        Some(OrchestrationV2TurnItem::RunInterruptRequest(request))
            if request.status == OrchestrationV2TurnItemStatus::Completed =>
        {
            let OrchestrationV2TurnItemRunInterruptRequest { message, .. } = *request;
            Some(message)
        }
        _ => None,
    })
}

/// The row of a run's signal, at the end of the run's positions.
fn signal_base(
    run: &Ref,
    stored: &OrchestrationV2Run,
    root: &OrchestrationV2ExecutionNode,
    signal: &str,
    status: OrchestrationV2TurnItemStatus,
    title: &str,
    at: DateTimeUtc,
) -> ItemBase {
    ItemBase {
        id: ids::run_signal_turn_item(&run.run_id, signal),
        thread_id: run.thread_id.clone(),
        run_id: Some(run.run_id.clone()),
        node_id: Some(run.root_node_id.clone()),
        provider_thread_id: Some(run.provider_thread_id.clone()),
        provider_turn_id: root.provider_turn_id.clone(),
        native_item_ref: None,
        parent_item_id: None,
        ordinal: stored.ordinal * 100 + 98,
        status,
        title: Some(title.to_owned()),
        started_at: Some(at),
        completed_at: Some(at),
        updated_at: at,
        tool_non_execution_kind: None,
        tool_surface: None,
        tool_icon: None,
        tool_source: None,
    }
}

fn stop_result(
    run: &Ref,
    stored: &OrchestrationV2Run,
    root: &OrchestrationV2ExecutionNode,
    reason: Option<String>,
    at: DateTimeUtc,
    move_confirmation: Option<String>,
) -> OrchestrationV2TurnItem {
    let mut base = signal_base(
        run,
        stored,
        root,
        STOP_RESULT,
        OrchestrationV2TurnItemStatus::Interrupted,
        "Interrupted",
        at,
    );
    base.parent_item_id = Some(ids::run_signal_turn_item(&run.run_id, STOP_REQUEST));
    turn_item!(base, RunInterruptResult(OrchestrationV2TurnItemRunInterruptResult) {
        move_confirmation: move_confirmation,
        message: reason.unwrap_or_else(|| STOPPED_BY_PROVIDER.to_owned()),
    })
}

/// The call that moves the thread to another worktree: detaching its session can stop it before
/// it reports success.
fn handoff_tool(
    tx: &Tx<'_>,
    run: &Ref,
    branch: Option<&str>,
    terminal: &TurnTerminal,
) -> Result<Option<OrchestrationV2TurnItem>, Error> {
    use OrchestrationV2TurnItemStatus as Status;
    let items = reads::turn_items(tx.conn(), &run.thread_id)?;
    Ok(items.into_iter().rev().find(|item| {
        let OrchestrationV2TurnItem::DynamicTool(tool) = item else {
            return false;
        };
        let other_branch = tool
            .input
            .get("branch")
            .is_some_and(|wanted| wanted.as_str() != branch);
        tool.run_id.as_ref() == Some(&run.run_id)
            && matches!(
                tool.status,
                Status::Pending
                    | Status::Running
                    | Status::Waiting
                    | Status::Interrupted
                    | Status::Cancelled
            )
            && tool.provider_thread_id.as_ref() == Some(&run.provider_thread_id)
            && tool
                .provider_turn_id
                .as_ref()
                .is_none_or(|turn| *turn == terminal.provider_turn_id)
            && tool.tool_non_execution_kind.as_deref() != Some("declined")
            && tool.tool_name.as_deref().is_some_and(is_handoff_tool)
            && !other_branch
    }))
}

fn is_handoff_tool(name: &str) -> bool {
    name.strip_suffix(WORKTREE_HANDOFF_TOOL)
        .is_some_and(|prefix| prefix.is_empty() || prefix.ends_with(['_', '.', '/', ':']))
}

/// Ends the run, unless it has already moved on. Returns what was written.
pub(super) fn finalize(
    tx: &mut Tx<'_>,
    ingest: &Ingest,
    ending: &Ending,
) -> Result<Vec<StoredEvent>, Error> {
    let run = &ending.run;
    let conn = tx.conn();
    let Some(stored) = reads::run(conn, &run.run_id)? else {
        return Ok(Vec::new());
    };
    let Some(root) = reads::node(conn, &run.root_node_id)? else {
        return Ok(Vec::new());
    };
    let mut out = Events {
        ingest,
        run,
        instance_id: stored.provider_instance_id.clone(),
        at: ingest.clock.now(),
        events: Vec::new(),
    };
    let mut terminal = ending.terminal.clone();
    let current = stored.active_attempt_id.as_ref() == Some(&run.attempt_id);
    if !current || stored.status != OrchestrationV2RunStatus::Running {
        // Someone else settled it. A Stop of this turn still gets its answer, and a dropped
        // prompt its handoffs.
        let starting_or_running = current
            && matches!(
                stored.status,
                OrchestrationV2RunStatus::Starting | OrchestrationV2RunStatus::Running
            );
        if !starting_or_running
            && terminal.status == TerminalStatus::Interrupted
            && stop_requested(tx, &run.run_id)?
        {
            let reason = stop_reason(tx, &run.run_id)?;
            let item = stop_result(run, &stored, &root, reason, out.at, None);
            out.item(item)?;
        }
        restore_handoffs(&mut out, &terminal, &ending.inline_handoffs)?;
        return write(tx, run, out.events, Vec::new(), None);
    }

    let conn = tx.conn();
    let thread = reads::thread(conn, &run.thread_id)?;
    // A workspace handoff detaches the session and stops the turn that asked for it: the run
    // completes, while its subagents still end as interrupted. A stored Stop stays in charge.
    let mut handoff = None;
    if terminal.status == TerminalStatus::Interrupted
        && thread
            .as_ref()
            .is_some_and(|thread| thread.worktree_path != run.worktree_path)
        && !stop_requested(tx, &run.run_id)?
    {
        let branch = thread.as_ref().and_then(|thread| thread.branch.as_deref());
        if thread
            .as_ref()
            .is_some_and(|thread| thread.worktree_path.is_some())
        {
            handoff = handoff_tool(tx, run, branch, &terminal)?;
        }
        terminal.status = TerminalStatus::Completed;
    }
    let status = terminal.status;
    let at = out.at;

    if !child_turns_continue(&ending.terminal)
        && let Some(cut) = cut(ending.terminal.status)
    {
        for ended in ending.open.ended(&run.thread_id, &run.run_id, cut, at) {
            out.ended(ended)?;
        }
    }
    if let Some(OrchestrationV2TurnItem::DynamicTool(mut tool)) = handoff {
        if let Some(node_id) = &tool.node_id
            && let Some(mut node) = reads::node(tx.conn(), node_id)?
            && node.kind == vanish_contracts::OrchestrationV2ExecutionNodeKind::ToolCall
        {
            node.status = OrchestrationV2ExecutionNodeStatus::Completed;
            node.completed_at = Some(at);
            let id = node.id.clone();
            let mut meta = out.meta()?;
            meta.node_id = Some(id);
            out.events
                .push(meta.event(EventBody::NodeUpdated(Box::new(node))));
        }
        tool.status = OrchestrationV2TurnItemStatus::Completed;
        tool.completed_at = Some(at);
        tool.updated_at = at;
        out.item(OrchestrationV2TurnItem::DynamicTool(tool))?;
    }
    for item in &ending.lost_tool_calls {
        let mut item = item.clone();
        end_item(&mut item, Cut::Interrupted.item(), at, at);
        out.ended(Ended::Item(Box::new(item)))?;
    }
    if let Some(turn) = &ending.abandoned_turn {
        out.push(EventBody::ProviderTurnUpdated(turn.clone()))?;
    }
    if let Some(mut attempt) = reads::run_attempts(tx.conn(), &run.thread_id)?
        .into_iter()
        .find(|attempt| attempt.id == run.attempt_id)
    {
        attempt.status = attempt_status(status);
        attempt.completed_at = Some(at);
        out.push(EventBody::RunAttemptUpdated(Box::new(attempt)))?;
    }
    if status == TerminalStatus::Interrupted {
        let reason = stop_reason(tx, &run.run_id)?.or_else(|| terminal.reason.clone());
        let confirmed = match thread.as_ref().and_then(|thread| thread.handoff.as_ref()) {
            Some(vanish_contracts::OrchestrationV2ThreadHandoff::Pending(pending))
                if ending.provider_reported
                    && pending.stop_first
                    && pending
                        .boundary
                        .as_deref()
                        .is_some_and(|b| b.run_id == run.run_id) =>
            {
                Some(pending.handoff_id.clone())
            }
            _ => None,
        };
        let item = stop_result(run, &stored, &root, reason, at, confirmed);
        out.item(item)?;
    }
    // Codex reports a hook that stops the turn as completed; keep its reason visible.
    if status == TerminalStatus::Completed
        && let Some(reason) = &ending.terminal.reason
        && ending.terminal.status == TerminalStatus::Completed
    {
        let base = signal_base(
            run,
            &stored,
            &root,
            STOP_REASON,
            OrchestrationV2TurnItemStatus::Completed,
            STOPPED_BY_PROVIDER,
            at,
        );
        let item = turn_item!(base, SystemNotice(OrchestrationV2TurnItemSystemNotice) {
            level: Some(OrchestrationV2TurnItemSystemNoticeLevel::Warning),
            mcp_sign_in: None,
            message: reason.clone(),
        });
        out.item(item)?;
    }
    if status == TerminalStatus::Failed
        && !ending.provider_reported
        && let Some(item) = failure_item(
            &terminal.driver,
            &terminal,
            &run.thread_id,
            Some(&run.run_id),
            Some(&run.root_node_id),
            at,
        )
    {
        out.item(item)?;
    }

    let mut finished = stored.clone();
    finished.status = run_status(status);
    finished.completed_at = Some(at);
    // The local running write precedes prompt delivery. A refusal there, or a
    // dropped prompt, must leave the approval available for a checked retry.
    if ending.provider_reported && terminal.prompt_dropped != Some(true) {
        finished.import_destination = None;
    }
    finished.permission_denied = (status == TerminalStatus::Completed
        && terminal.permission_denied == Some(true))
    .then(Default::default);
    out.push(EventBody::RunUpdated(Box::new(finished)))?;
    let mut node = root.clone();
    node.status = node_status(status);
    node.completed_at = Some(at);
    let scope_id = root.checkpoint_scope_id.clone();
    out.push(EventBody::NodeUpdated(Box::new(node)))?;
    let provider_thread = reads::provider_thread(tx.conn(), &run.provider_thread_id)?
        .or_else(|| ending.provider_thread.as_deref().cloned());
    if let Some(mut provider_thread) = provider_thread {
        provider_thread.status = match terminal.thread_disposition {
            ThreadDisposition::Broken => OrchestrationV2ProviderThreadStatus::Error,
            ThreadDisposition::Reusable => OrchestrationV2ProviderThreadStatus::Idle,
        };
        provider_thread.updated_at = at;
        let mut meta = out.meta()?;
        meta.run_id = None;
        meta.node_id = None;
        out.events
            .push(meta.event(EventBody::ProviderThreadUpdated(Box::new(provider_thread))));
    }
    restore_handoffs(&mut out, &terminal, &ending.inline_handoffs)?;

    // Every settled run, failed or stopped included, gets a rollback point for the next message,
    // queued ahead of later starts on the effect lane.
    let command = format!("command:effect:checkpoint.capture:{}", run.run_id);
    let command = CommandId::new(&command).map_err(|error| Error::StoredRecord {
        table: "outbox",
        cause: error.to_string(),
    })?;
    let effects = scope_id
        .map(|scope_id| PendingEffect {
            id: format!("effect:checkpoint.capture:{}", run.run_id),
            command_id: command.clone(),
            thread_id: run.thread_id.clone(),
            request: EffectRequest::CheckpointCapture {
                run_id: run.run_id.clone(),
                scope_id,
            },
            available_at: None,
        })
        .into_iter()
        .collect();
    // A failed attempt can leave a steer waiting forever ahead of its checkpoint.
    let cancel = (status == TerminalStatus::Failed).then(|| EffectCancellation {
        thread_ids: None,
        effect_types: vec![EffectType::ProviderTurnSteer],
        reason: format!("Run {} failed during steer delivery.", run.run_id),
    });
    write(tx, run, out.events, effects, cancel)
}

fn restore_handoffs(
    out: &mut Events<'_>,
    terminal: &TurnTerminal,
    handoffs: &[OrchestrationV2ContextHandoff],
) -> Result<(), Error> {
    if terminal.prompt_dropped != Some(true) {
        return Ok(());
    }
    for handoff in handoffs {
        let mut handoff = handoff.clone();
        handoff.updated_at = out.at;
        let mut meta = out.meta()?;
        meta.node_id = None;
        out.events
            .push(meta.event(EventBody::ContextHandoffUpdated(Box::new(handoff))));
    }
    Ok(())
}

fn write(
    tx: &mut Tx<'_>,
    run: &Ref,
    events: Vec<DomainEvent>,
    effects: Vec<PendingEffect>,
    cancel_effects: Option<EffectCancellation>,
) -> Result<Vec<StoredEvent>, Error> {
    if events.is_empty() {
        return Ok(Vec::new());
    }
    let write = Write {
        events,
        effects,
        cancel_effects,
        thread_id: Some(run.thread_id.clone()),
        keep_stored_context_usage: true,
        ..Write::default()
    };
    Ok(tx.write(write)?.unwrap_or_default())
}

/// The id of the turn item a turn that never started fails under.
pub(super) fn unstarted_turn_id(
    driver: &vanish_contracts::ProviderDriverKind,
    attempt_id: &vanish_contracts::RunAttemptId,
) -> vanish_contracts::ProviderTurnId {
    ids::provider_turn(driver, &format!("failed:{attempt_id}"))
}

/// Ends what outlived a root run and died with the provider's runtime: its subagents as failed
/// and the root thread's tool calls as interrupted. Only records still open are touched, so a
/// Stop that settled them meanwhile stands.
pub(super) fn end_lost(
    tx: &mut Tx<'_>,
    ingest: &Ingest,
    run: &Ref,
    instance_id: vanish_contracts::ProviderInstanceId,
    open: &OpenSubagents,
    tool_calls: impl IntoIterator<Item = TurnItemId>,
) -> Result<(), Error> {
    let conn = tx.conn();
    let mut threads = vec![run.thread_id.clone()];
    for thread_id in open
        .subagents
        .values()
        .map(|subagent| &subagent.thread_id)
        .chain(open.nodes.values().map(|node| &node.thread_id))
        .chain(
            open.child_turn_items
                .values()
                .map(|item| bridge::item_scope(item).0),
        )
    {
        if !threads.contains(thread_id) {
            threads.push(thread_id.clone());
        }
    }
    let mut out = Events {
        ingest,
        run,
        instance_id,
        at: ingest.clock.now(),
        events: Vec::new(),
    };
    for thread_id in &threads {
        for subagent in reads::subagents(conn, thread_id)? {
            if !bridge::is_active(subagent.status) {
                continue;
            }
            let child = subagent.child_thread_id.clone();
            let mut lost = OpenSubagents::default();
            if let Some(item) = open.turn_items.get(&subagent.id)
                && let Some(item) = reads::turn_item(conn, bridge::item_id(item))?
            {
                lost.turn_items.insert(subagent.id.clone(), item);
            }
            if let Some(child) = &child {
                lost.child_threads.insert(child.clone());
                for item in reads::open_turn_items(conn, child)? {
                    let id = bridge::item_id(&item);
                    if open.child_turn_items.contains_key(id) {
                        lost.child_turn_items.insert(id.clone(), item);
                    }
                }
            }
            for node_id in open
                .nodes
                .values()
                .filter(|node| node.id == subagent.id || Some(&node.thread_id) == child.as_ref())
                .map(|node| &node.id)
                .chain([&subagent.id])
            {
                if let Some(node) = reads::node(conn, node_id)? {
                    lost.nodes.insert(node.id.clone(), node);
                }
            }
            lost.subagents.insert(subagent.id.clone(), subagent);
            for ended in lost.ended(&run.thread_id, &run.run_id, Cut::Failed, out.at) {
                out.ended(ended)?;
            }
        }
    }
    for mut item in stored_items(tx, tool_calls)? {
        end_item(&mut item, Cut::Interrupted.item(), out.at, out.at);
        out.ended(Ended::Item(Box::new(item)))?;
    }
    write(tx, run, out.events, Vec::new(), None)?;
    Ok(())
}

/// Ids of the items `lost` names.
pub(super) fn stored_items(
    tx: &Tx<'_>,
    ids: impl IntoIterator<Item = TurnItemId>,
) -> Result<Vec<OrchestrationV2TurnItem>, Error> {
    let mut items = Vec::new();
    for id in ids {
        if let Some(item) = reads::turn_item(tx.conn(), &id)?
            && bridge::is_active(item_status(&item))
        {
            items.push(item);
        }
    }
    Ok(items)
}
