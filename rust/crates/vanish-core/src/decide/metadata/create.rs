//! `thread.create`, with the first message when the command brings one.

use vanish_contracts::{
    DateTimeUtc, MessageId, OrchestrationV2AppThread, OrchestrationV2AppThreadLineage,
    OrchestrationV2CommandMessageDispatch as MessageDispatch,
    OrchestrationV2CommandMessageDispatchDispatchMode as DispatchMode,
    OrchestrationV2CommandMessageDispatchDispatchModeDeferStart as DeferStart,
    OrchestrationV2CommandMessageDispatchDispatchModeStartImmediately as StartImmediately,
    OrchestrationV2CommandThreadCreate, OrchestrationV2CommandThreadCreateImportedNativeThread,
    OrchestrationV2NativeRefStrength, OrchestrationV2ProviderRef, OrchestrationV2ProviderThread,
    OrchestrationV2ProviderThreadStatus, ThreadPullRequestLink, ThreadPullRequestLinkSource, lit,
};

use crate::decide::thread_change::queued_message;
use crate::decide::{PlanBuilder, messages};
use crate::ids;
use crate::model::{Error, EventBody};
use crate::store::reads;

pub(super) fn create(
    plan: &mut PlanBuilder<'_>,
    command: &OrchestrationV2CommandThreadCreate,
) -> Result<(), Error> {
    let thread_id = &command.thread_id;
    // A deleted thread keeps its id: another one under it would overwrite its history.
    if plan.thread(thread_id)?.is_some() {
        return Err(Error::ThreadAlreadyExists {
            command_id: command.command_id.clone(),
            thread_id: thread_id.clone(),
        });
    }
    let decision = plan.decision();
    let thread = new_thread(
        command,
        decision.now,
        decision.facts.settings.thread_groups_enabled,
    );
    let meta = plan
        .meta(thread_id)?
        .instance(&command.model_selection.instance_id);
    plan.push(meta, EventBody::ThreadCreated(Box::new(thread)));
    if let Some(imported) = &command.imported_native_thread {
        attach_native_thread(plan, command, imported)?;
    }
    // A later command for the first message would leave a thread without a run, which every
    // client shows as idle until that command lands.
    match first_message(command) {
        Some(message) => messages::send(plan, &message, false),
        None => Ok(()),
    }
}

pub(crate) fn new_thread(
    command: &OrchestrationV2CommandThreadCreate,
    now: DateTimeUtc,
    groups_enabled: bool,
) -> OrchestrationV2AppThread {
    let review = command
        .review_pull_request
        .as_ref()
        .map(|review| ThreadPullRequestLink {
            host: review.host.clone(),
            repository: review.repository.clone(),
            number: review.number,
            url: review.url.clone(),
            repository_web_url: None,
            source: ThreadPullRequestLinkSource::Agent,
            review_target: Some(true),
            linked_at: now.to_string(),
            snapshot: None,
            stack: None,
            watch: None,
            ended_watch: None,
        });
    // Only work that came over a link names a parent on another machine: a client cannot claim
    // one.
    let delegated_from = command
        .delegated_from
        .clone()
        .filter(|_| command.link_origin.is_some());
    OrchestrationV2AppThread {
        created_by: command.created_by,
        creation_source: command.creation_source,
        id: command.thread_id.clone(),
        project_id: command.project_id.clone(),
        title: command.title.clone(),
        provider_instance_id: command.model_selection.instance_id.clone(),
        model_selection: command.model_selection.clone(),
        runtime_mode: command.runtime_mode,
        interaction_mode: command.interaction_mode,
        branch: command.branch.clone(),
        worktree_path: command.worktree_path.clone(),
        linked_pull_request: None,
        pull_requests: Some(review.into_iter().collect()),
        branch_pull_request: None,
        active_provider_thread_id: None,
        history_origin: None,
        link_origin: command.link_origin.clone(),
        launched_from: command
            .launched_from
            .clone()
            .filter(|_| delegated_from.is_none()),
        delegated_from,
        workflow_run: command.workflow_run.clone(),
        handoff: None,
        moved_subagent_branches: None,
        lineage: OrchestrationV2AppThreadLineage {
            parent_thread_id: None,
            relationship_to_parent: None,
            root_thread_id: command.thread_id.clone(),
            side_chat: None,
            side_chat_context_thread_id: None,
            workflow_step: command.workflow_run.is_some().then_some(true),
        },
        forked_from: None,
        created_at: now,
        updated_at: now,
        archived_at: None,
        settled_override: None,
        settled_at: None,
        unsettled_at: None,
        snoozed_until: Some(None),
        snoozed_at: Some(None),
        last_snooze_wake_at: None,
        limit_recovery: None,
        pinned_at: None,
        auto_settle_disabled_at: None,
        pin_order_key: None,
        active_order_key: None,
        active_order_at: None,
        tags: None,
        // Clients hide groups while the setting is off: a thread one still asks to group starts
        // without.
        group: command
            .group
            .clone()
            .filter(|_| groups_enabled)
            .map(Some),
        tool_overrides: command.tool_overrides.clone(),
        last_visited_at: None,
        opens: None,
        title_regeneration: None,
        last_title_regeneration: None,
        title_renamed: command.title_renamed.filter(|renamed| *renamed),
        rollback_request_id: None,
        rollback_failure: None,
        rollback_unrestored: None,
        deleted_at: None,
    }
}

/// The record of a chat the provider already has.
fn attach_native_thread(
    plan: &mut PlanBuilder<'_>,
    command: &OrchestrationV2CommandThreadCreate,
    imported: &OrchestrationV2CommandThreadCreateImportedNativeThread,
) -> Result<(), Error> {
    let now = plan.decision().now;
    let thread_id = &command.thread_id;
    let instance = &command.model_selection.instance_id;
    let native = &imported.r#ref;
    let mut id = ids::provider_thread(&native.driver, Some(instance), &native.native_id);
    // A deleted thread keeps the provider record its runs name.
    if reads::provider_thread(plan.decision().view.conn(), &id)?.is_some() {
        id = ids::reimported_provider_thread(&id, thread_id);
    }
    let meta = plan
        .meta(thread_id)?
        .driver(&native.driver)
        .instance(instance);
    plan.push(
        meta,
        EventBody::ProviderThreadUpdated(Box::new(OrchestrationV2ProviderThread {
            id,
            driver: native.driver.clone(),
            provider_instance_id: instance.clone(),
            provider_session_id: None,
            app_thread_id: Some(thread_id.clone()),
            owner_node_id: None,
            native_thread_ref: Some(OrchestrationV2ProviderRef {
                driver: native.driver.clone(),
                native_id: Some(native.native_id.clone()),
                strength: OrchestrationV2NativeRefStrength::Strong,
                fingerprint: None,
                ordinal: None,
            }),
            native_conversation_head_ref: None,
            status: OrchestrationV2ProviderThreadStatus::NotLoaded,
            first_run_ordinal: None,
            last_run_ordinal: None,
            handoff_ids: Vec::new(),
            forked_from: None,
            pending_background_tasks: Vec::new(),
            context_usage: None,
            native_metadata: imported.metadata.clone(),
            goal: None,
            created_at: now,
            updated_at: now,
        })),
    );
    Ok(())
}

fn first_message(command: &OrchestrationV2CommandThreadCreate) -> Option<MessageDispatch> {
    let first = command.initial_message.as_ref()?;
    let message_id: MessageId = first.message_id.clone();
    let mut message = queued_message(
        &command.command_id,
        &command.thread_id,
        message_id,
        first.text.clone(),
    );
    message.created_by = command.created_by;
    message.creation_source = command.creation_source;
    message.attachments.clone_from(&first.attachments);
    message.context.clone_from(&first.context);
    message.title_seed.clone_from(&first.title_seed);
    message
        .scheduled_task_id
        .clone_from(&first.scheduled_task_id);
    message.sender_thread_id.clone_from(&first.sender_thread_id);
    message.linked_sender.clone_from(&first.linked_sender);
    message.output_schema.clone_from(&first.output_schema);
    message.model_selection = Some(command.model_selection.clone());
    message.dispatch_mode = match &first.workspace_strategy {
        None => DispatchMode::StartImmediately(StartImmediately {
            r#type: lit::StartImmediately,
        }),
        strategy => DispatchMode::DeferStart(DeferStart {
            r#type: lit::DeferStart,
            workspace_strategy: strategy.clone(),
        }),
    };
    Some(message)
}
