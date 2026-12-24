//! Thread creation and thread metadata: archive, delete, pins, tags, groups, modes, titles, pull
//! requests, watches and workspace moves.

mod archive;
mod cascade;
mod create;
mod delete;
mod group;
mod opens;
mod pull_requests;
mod update;
mod workspace;

use vanish_contracts::{
    DateTimeUtc, OrchestrationV2AppThread, OrchestrationV2AppThreadLastTitleRegeneration,
    OrchestrationV2AppThreadSettledOverride as Settled, OrchestrationV2Command as Client,
    OrchestrationV2CommandThreadTitleRegenerationComplete, OrchestrationV2CommandThreadVisit,
    OrchestrationV2DomainEventThreadArchivedType as ThreadEvent, OrchestrationV2RunStatus,
    OrchestrationV2ThreadVisit, RuntimeMode, StoredThreadTags, ThreadToolOverrides,
};

pub(crate) use cascade::cascade;
pub(super) use pull_requests::end_watches;

use super::PlanBuilder;
use super::thread_change::Change;
use crate::model::{Command, EffectRequest, Error, EventBody, ServerCommand};
use crate::read;

/// Plans the commands [`super::decide`] sends here.
pub(super) fn decide(plan: &mut PlanBuilder<'_>, command: &Command) -> Result<(), Error> {
    match command {
        Command::Client(client) => match client.as_ref() {
            Client::ThreadCreate(create) => create::create(plan, create),
            Client::ThreadDelete(delete) => delete::delete(plan, delete),
            Client::ThreadArchive(_) => archive::archive(plan, command),
            Client::ThreadUnarchive(_) => archive::unarchive(plan, command),
            client => decide_client(plan, client, &Change::of(plan, command)?),
        },
        Command::Server(server) => {
            let change = Change::of(plan, command)?;
            match server.as_ref() {
                ServerCommand::ThreadWorkspaceMove {
                    project_id,
                    worktree_path,
                    expected_project_id,
                    expected_worktree_path,
                    ..
                } => workspace::move_to(
                    plan,
                    &change,
                    &workspace::Destination {
                        project_id,
                        worktree_path: worktree_path.as_deref(),
                        expected_project_id,
                        expected_worktree_path: expected_worktree_path.as_deref(),
                    },
                ),
                ServerCommand::ThreadProjectAdoptFolder { project_id, .. } => {
                    workspace::adopt_folder(plan, &change, project_id)
                }
                ServerCommand::ThreadPullRequestWatchChecksReopen { after_push, .. } => {
                    pull_requests::reopen_checks(plan, &change, *after_push == Some(true))
                }
                ServerCommand::ThreadPullRequestWatchSync {
                    watch,
                    others,
                    wake,
                    ..
                } => pull_requests::sync_watches(
                    plan,
                    &change,
                    watch,
                    others.as_deref().unwrap_or_default(),
                    wake.as_deref(),
                ),
                _ => Ok(()),
            }
        }
    }
}

fn decide_client(
    plan: &mut PlanBuilder<'_>,
    command: &Client,
    change: &Change,
) -> Result<(), Error> {
    match command {
        Client::ThreadMetadataUpdate(command) => update::update(plan, change, command),
        Client::ThreadGroupSet(command) => group::set(plan, change, command),
        Client::ThreadVisit(command) => visit(plan, change, command),
        Client::ThreadMarkUnread(_) => mark_unread(plan, change),
        Client::ThreadRuntimeModeSet(command) => {
            set_runtime_mode(plan, change, &command.runtime_mode)
        }
        Client::ThreadToolOverridesSet(command) => {
            set_tool_overrides(plan, change, &command.tool_overrides)
        }
        Client::ThreadTitleRegenerationComplete(command) => {
            complete_title(plan, change, command)
        }
        Client::ThreadPullRequestLink(command) => pull_requests::link(plan, change, command),
        Client::ThreadPullRequestUnlink(command) => pull_requests::unlink(plan, change, command),
        Client::ThreadPullRequestLinkSync(command) => {
            pull_requests::sync_link(plan, change, command)
        }
        Client::ThreadPullRequestWatch(command) => pull_requests::watch(plan, change, command),
        Client::ThreadPullRequestSync(command) => {
            pull_requests::sync_thread(plan, change, command)
        }
        // Issues are not part of this server. Old clients can still ask.
        command => {
            let now = plan.decision().now;
            match place(change, command, now)? {
                Some((kind, updated)) => change.commit(plan, kind, updated),
                None => Ok(()),
            }
        }
    }
}

/// Pins, order, tags and the interaction mode: changes of the thread alone.
fn place(
    change: &Change,
    command: &Client,
    now: DateTimeUtc,
) -> Result<Option<(ThreadEvent, OrchestrationV2AppThread)>, Error> {
    let mut thread = (*change.thread).clone();
    let pinned = thread.pinned_at.flatten().is_some();
    let kind = match command {
        Client::ThreadPin(command) => {
            change.ensure_not_archived()?;
            let settled = change.is_settled();
            let snoozed = thread.snoozed_until.flatten().is_some();
            if !pinned {
                thread.pinned_at = Some(Some(now));
                if let Some(key) = &command.order_key {
                    thread.pin_order_key = Some(Some(key.clone()));
                }
            }
            if settled {
                thread.settled_override = Some(Settled::Active);
                thread.settled_at = None;
                thread.unsettled_at = Some(Some(now));
            }
            thread.snoozed_until = Some(None);
            thread.snoozed_at = Some(None);
            if snoozed {
                thread.last_snooze_wake_at = Some(Some(now));
            }
            if !pinned || settled || snoozed {
                thread.updated_at = now;
            }
            ThreadEvent::ThreadPinned
        }
        Client::ThreadUnpin(_) => {
            change.ensure_not_archived()?;
            thread.pinned_at = Some(None);
            thread.pin_order_key = Some(None);
            if pinned {
                thread.updated_at = now;
            }
            ThreadEvent::ThreadUnpinned
        }
        Client::ThreadPinReorder(command) => {
            change.ensure_not_archived()?;
            // A reorder that raced an unpin must not bring the cleared pin back.
            if !pinned {
                return Err(change.refuse_thread("is not pinned and cannot be reordered."));
            }
            let key = Some(Some(command.order_key.clone()));
            if thread.pin_order_key != key {
                thread.updated_at = now;
            }
            thread.pin_order_key = key;
            ThreadEvent::ThreadPinReordered
        }
        Client::ThreadActiveReorder(command) => {
            change.ensure_not_archived()?;
            if pinned || change.is_settled() {
                return Err(change.refuse_thread("is not active and cannot be reordered."));
            }
            thread.active_order_key = Some(Some(command.order_key.clone()));
            thread.active_order_at = Some(Some(now));
            ThreadEvent::ThreadActiveReordered
        }
        Client::ThreadTagSet(command) => {
            let StoredThreadTags(tags) = thread.tags.get_or_insert_default();
            if !command.tagged {
                tags.retain(|tag| *tag != command.tag);
            } else if !tags.contains(&command.tag) {
                tags.push(command.tag.clone());
            }
            ThreadEvent::ThreadTagsUpdated
        }
        Client::ThreadInteractionModeSet(command) => {
            thread.interaction_mode = command.interaction_mode.clone();
            thread.updated_at = now;
            ThreadEvent::ThreadInteractionModeUpdated
        }
        _ => return Ok(None),
    };
    Ok(Some((kind, thread)))
}

/// `thread.visit`. Only the read state changes: neither `updatedAt` nor a copy of the thread, so
/// that a read receipt costs the same on every thread.
fn visit(
    plan: &mut PlanBuilder<'_>,
    change: &Change,
    command: &OrchestrationV2CommandThreadVisit,
) -> Result<(), Error> {
    let thread = &change.thread;
    let visited_at = DateTimeUtc::parse(&command.visited_at).ok_or_else(|| {
        change.refuse_thread(&format!(
            "visit time {} is not a valid timestamp.",
            command.visited_at
        ))
    })?;
    let forward = thread.last_visited_at.is_none_or(|last| visited_at > last);
    // Opens are timed by this clock, so that devices with skewed clocks agree.
    let opens = (command.opened == Some(true)).then(|| {
        opens::record(
            thread.opens.as_ref().and_then(Option::as_ref),
            plan.decision().now,
            command.search_query.as_deref().unwrap_or_default(),
        )
    });
    if !forward && opens.is_none() {
        return Ok(());
    }
    let meta = plan
        .meta(&change.thread_id)?
        .instance(&thread.provider_instance_id);
    plan.push(
        meta,
        EventBody::ThreadVisitRecorded(Box::new(OrchestrationV2ThreadVisit {
            last_visited_at: if forward {
                Some(visited_at)
            } else {
                thread.last_visited_at
            },
            opens: opens.map(Some),
        })),
    );
    Ok(())
}

/// `thread.mark-unread`: the last visit moves to just before the latest run ended.
fn mark_unread(plan: &mut PlanBuilder<'_>, change: &Change) -> Result<(), Error> {
    let now = plan.decision().now;
    let ended = read::thread_shell(plan.decision().view.conn(), &change.thread_id)?
        .and_then(|shell| shell.latest_run_completed_at.flatten())
        .ok_or_else(|| change.refuse_thread("has no completed run to mark unread."))?;
    let mut thread = (*change.thread).clone();
    thread.last_visited_at = DateTimeUtc::from_epoch_millis(ended.epoch_millis() - 1).ok();
    // A snooze that is over is taken back before the visit is, so its settlement timer stays.
    if let Some(woke) = thread.snoozed_until.flatten().filter(|until| *until <= now) {
        thread.snoozed_until = Some(None);
        thread.snoozed_at = Some(None);
        thread.last_snooze_wake_at = Some(Some(woke));
    }
    change.commit(plan, ThreadEvent::ThreadMarkedUnread, thread)
}

fn set_runtime_mode(
    plan: &mut PlanBuilder<'_>,
    change: &Change,
    mode: &RuntimeMode,
) -> Result<(), Error> {
    let mut replaced = change.live_sessions(plan)?;
    replaced.retain(|session| {
        !session
            .capabilities
            .sessions
            .supports_runtime_mode_switch_in_session
    });
    if !replaced.is_empty() {
        // The thread can keep an idle session of another provider; only the active run's counts.
        let active = plan
            .decision()
            .view
            .live_runs(&change.thread_id)?
            .iter()
            .any(|run| {
                matches!(
                    run.status,
                    OrchestrationV2RunStatus::Starting | OrchestrationV2RunStatus::Running
                ) && replaced
                    .iter()
                    .any(|session| session.provider_instance_id == run.provider_instance_id)
            });
        if active {
            return Err(change.refuse_thread(
                "has an active turn. Stop the current turn to change the runtime mode.",
            ));
        }
        change.ensure_no_background_work(plan, &replaced)?;
    }
    let mut thread = (*change.thread).clone();
    thread.runtime_mode = mode.clone();
    thread.updated_at = plan.decision().now;
    change.commit(plan, ThreadEvent::ThreadRuntimeModeUpdated, thread)?;
    change.detach(plan, &replaced, "Runtime mode changed.", false)
}

/// Whether both turn the same tools on and off. An empty list says what an absent one does.
fn same_tools(left: &ThreadToolOverrides, right: Option<&ThreadToolOverrides>) -> bool {
    let empty = indexmap::IndexMap::new();
    let lists = |tools: Option<&ThreadToolOverrides>| {
        let tools = tools.cloned();
        let (servers, skills) =
            tools.map_or((None, None), |tools| (tools.mcp_servers, tools.skills));
        (
            servers.unwrap_or_else(|| empty.clone()),
            skills.unwrap_or_else(|| empty.clone()),
        )
    };
    lists(Some(left)) == lists(right)
}

/// `thread.tool-overrides.set`: a session's tools are fixed when it opens.
fn set_tool_overrides(
    plan: &mut PlanBuilder<'_>,
    change: &Change,
    tools: &ThreadToolOverrides,
) -> Result<(), Error> {
    let mut replaced = Vec::new();
    if !same_tools(tools, change.thread.tool_overrides.as_ref()) {
        replaced = change.live_sessions(plan)?;
        change.ensure_no_background_work(plan, &replaced)?;
        if change.has_unfinished_work(plan)? {
            return Err(
                change.refuse("Tools can change once the thread's current work finishes.")
            );
        }
    }
    let mut thread = (*change.thread).clone();
    thread.tool_overrides = Some(tools.clone());
    change.commit(plan, ThreadEvent::ThreadToolOverridesUpdated, thread)?;
    change.detach(plan, &replaced, "Tools changed.", false)
}

/// `thread.title.regeneration.complete`. An answer to an older request changes nothing.
fn complete_title(
    plan: &mut PlanBuilder<'_>,
    change: &Change,
    command: &OrchestrationV2CommandThreadTitleRegenerationComplete,
) -> Result<(), Error> {
    let now = plan.decision().now;
    let mut thread = (*change.thread).clone();
    let asked = thread
        .title_regeneration
        .as_ref()
        .and_then(Option::as_ref)
        .is_some_and(|asked| asked.request_id == command.request_id);
    if asked {
        if let Some(title) = &command.title {
            thread.title.clone_from(title);
            thread.title_renamed = Some(false);
        } else if thread.title_renamed != Some(true) {
            thread.title_renamed = Some(false);
        }
        if let Some(outcome) = &command.outcome {
            thread.last_title_regeneration =
                Some(Some(OrchestrationV2AppThreadLastTitleRegeneration {
                    status: outcome.status.clone(),
                    message: outcome.message.clone(),
                    request_id: command.request_id.clone(),
                    completed_at: now,
                }));
        }
        thread.title_regeneration = Some(None);
        thread.updated_at = now;
    }
    let title = thread.title.clone();
    change.commit(plan, ThreadEvent::ThreadMetadataUpdated, thread)?;
    apply_title(plan, change, title);
    Ok(())
}

/// Tells the provider a changed title. Queued even while no session is live: a turn start on its
/// way opens one first.
fn apply_title(plan: &mut PlanBuilder<'_>, change: &Change, title: String) {
    if title != change.thread.title {
        change.effect(
            plan,
            "provider-session.apply-thread-title",
            EffectRequest::ProviderSessionApplyThreadTitle { title },
        );
    }
}
