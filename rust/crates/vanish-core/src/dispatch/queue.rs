//! The queue of a thread: starting its next run, and queueing again the steers no provider read.

use std::sync::atomic::Ordering;

use serde_json::{Map, Value, json};
use vanish_contracts::{
    DateTimeUtc, OrchestrationV2ConversationMessage as Message, OrchestrationV2CreationSource,
    OrchestrationV2LatestVisibleMessageSummaryRole as Role, OrchestrationV2NotificationSource,
    OrchestrationV2Run, OrchestrationV2RunStatus as RunStatus, OrchestrationV2TurnItem,
    OrchestrationV2TurnItemStatus as ItemStatus, OrchestrationV2TurnItemSystemNotice, RunId,
    ThreadId, lit,
};

use super::command::Waiting;
use super::{Dispatcher, Rewind, StartQueued};
use crate::decide::FactScope;
use crate::decide::delegation::is_unread_steer;
use crate::decide::items::TurnItemExt;
use crate::decide::queue::start::{self, QueueStart, QueueStep};
use crate::decide::{Decision, View};
use crate::ids;
use crate::model::{
    BoxFuture, Command, DecideContext, DispatchOptions, DomainEvent, EffectRequest, Error,
    EventBody, EventMeta, Facts, IdRequest, Plan, Write,
};
use crate::store::{Tx, reads};

/// Steps one start may take before it counts as stuck: every step settles a queued run.
const MAX_STEPS: usize = 10_000;

fn write_plan(tx: &mut Tx<'_>, plan: Plan) -> Result<(), Error> {
    if plan.events.is_empty() && plan.effects.is_empty() {
        return Ok(());
    }
    tx.write(Write {
        events: plan.events,
        effects: plan.effects,
        ..Write::default()
    })?;
    Ok(())
}

/// A steer no provider read, with what queues it again.
struct Unread {
    item: OrchestrationV2TurnItem,
    run: OrchestrationV2Run,
    message: Message,
}

struct FollowUp {
    unread: Unread,
    model_selection: Option<Value>,
    after_run_ordinal: u64,
}

impl Dispatcher {
    /// Starts the thread's next queued run when nothing runs.
    ///
    /// # Errors
    ///
    /// The store. A run that cannot start is stored as failed.
    pub async fn start_next_queued_run(
        &self,
        thread_id: &ThreadId,
        why: StartQueued,
    ) -> Result<(), Error> {
        let _lock = self.lock_thread(thread_id).await;
        self.start_queued_locked(thread_id, why).await
    }

    pub(super) async fn start_queued_locked(
        &self,
        thread_id: &ThreadId,
        why: StartQueued,
    ) -> Result<(), Error> {
        let facts = self.facts(FactScope::Thread(thread_id)).await;
        self.start_queued_with(thread_id, why, facts).await
    }

    pub(super) async fn start_queued_with(
        &self,
        thread_id: &ThreadId,
        why: StartQueued,
        facts: Facts,
    ) -> Result<(), Error> {
        let start = QueueStart {
            queued_run_id: why.queued_run_id.clone(),
            latest_run_ended: why.latest_run_ended,
            user_started: why.user_started,
        };
        match self.run_queue(thread_id, why, start, facts).await {
            Ok(()) => Ok(()),
            Err((queued_run_id, error)) => {
                tracing::warn!(thread = %thread_id, %error, "queued run could not start");
                self.fail_queued_start(thread_id, queued_run_id, error)
                    .await
            }
        }
    }

    async fn run_queue(
        &self,
        thread_id: &ThreadId,
        why: StartQueued,
        start: QueueStart,
        facts: Facts,
    ) -> Result<(), (Option<RunId>, Error)> {
        let named = start.queued_run_id.clone();
        let env = self.env.clone();
        let deferred_start = self
            .rewinds()
            .get(thread_id)
            .filter(|rewind| rewind.selected)
            .map(|rewind| rewind.run_id.clone());
        let edited = self.state.edits.runs();
        let id = thread_id.clone();
        let waiting = self
            .env
            .store
            .transact(move |tx| {
                let mut start = start;
                let mut second_pass = false;
                let context = DecideContext {
                    deferred_start,
                    edited,
                    ..DecideContext::default()
                };
                for _ in 0..MAX_STEPS {
                    let step = {
                        let view = View::new(tx.conn());
                        let decision = Decision {
                            view: &view,
                            facts: &facts,
                            context: &context,
                            now: env.clock.now(),
                            ids: env.ids.as_ref(),
                        };
                        start::step(&decision, &id, &start)?
                    };
                    match step {
                        QueueStep::Done(plan) => {
                            write_plan(tx, plan)?;
                            return Ok(None);
                        }
                        QueueStep::Again(plan) => write_plan(tx, plan)?,
                        QueueStep::Dropped(plan) => {
                            write_plan(tx, plan)?;
                            start.queued_run_id = None;
                        }
                        QueueStep::Rerun(plan) => {
                            write_plan(tx, plan)?;
                            if second_pass {
                                return Ok(None);
                            }
                            second_pass = true;
                            start = QueueStart::default();
                        }
                        QueueStep::AwaitEffect { effect_id, run_id } => {
                            return Ok(Some((effect_id, run_id)));
                        }
                    }
                }
                Err(Error::Projection {
                    thread_id: id.clone(),
                    cause: Some("the queue did not settle".to_owned()),
                })
            })
            .await
            .map_err(|error| (named, error))?;
        if let Some((effect_id, run_id)) = waiting {
            self.resume_after_rewind(thread_id.clone(), run_id, effect_id, why);
        }
        Ok(())
    }

    /// Waits outside the lock the rewind needs. Starting reads the outbox again, so a wait that
    /// fails does no harm.
    fn resume_after_rewind(
        &self,
        thread_id: ThreadId,
        run_id: RunId,
        effect_id: String,
        why: StartQueued,
    ) {
        let token = self.state.rewind_tokens.fetch_add(1, Ordering::Relaxed);
        let rewind = Rewind {
            run_id,
            selected: why.queued_run_id.is_some(),
            token,
        };
        self.rewinds().insert(thread_id.clone(), rewind);
        let dispatcher = self.clone();
        tokio::spawn(async move {
            if let Err(error) = dispatcher.env.store.effect_settled(&effect_id).await {
                tracing::warn!(thread = %thread_id, %error, "rewind not waited for");
            }
            let _lock = dispatcher.lock_thread(&thread_id).await;
            {
                let mut rewinds = dispatcher.rewinds();
                if rewinds
                    .get(&thread_id)
                    .is_none_or(|wait| wait.token != token)
                {
                    return;
                }
                rewinds.remove(&thread_id);
            }
            if let Err(error) = dispatcher.start_queued_boxed(&thread_id, why).await {
                tracing::warn!(thread = %thread_id, %error, "queue not resumed after a rewind");
            }
        });
    }

    fn start_queued_boxed<'a>(
        &'a self,
        thread_id: &'a ThreadId,
        why: StartQueued,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(self.start_queued_locked(thread_id, why))
    }

    async fn fail_queued_start(
        &self,
        thread_id: &ThreadId,
        queued_run_id: Option<RunId>,
        cause: Error,
    ) -> Result<(), Error> {
        let facts = self.facts(FactScope::Stored).await;
        let env = self.env.clone();
        let id = thread_id.clone();
        self.env
            .store
            .transact(move |tx| {
                let plan = {
                    let view = View::new(tx.conn());
                    let context = DecideContext::default();
                    let decision = Decision {
                        view: &view,
                        facts: &facts,
                        context: &context,
                        now: env.clock.now(),
                        ids: env.ids.as_ref(),
                    };
                    start::fail(&decision, &id, queued_run_id.as_ref(), &cause, false)?
                };
                write_plan(tx, plan)
            })
            .await
    }

    /// Queues again the steers no provider read.
    ///
    /// # Errors
    ///
    /// The store. A steer that cannot be queued again is logged.
    pub async fn requeue_unread_steers(&self, thread_id: &ThreadId) -> Result<(), Error> {
        let _lock = self.lock_thread(thread_id).await;
        self.requeue_locked(thread_id).await
    }

    pub(super) async fn requeue_locked(&self, thread_id: &ThreadId) -> Result<(), Error> {
        let id = thread_id.clone();
        let unread = self
            .env
            .store
            .read(move |conn| unread_steers(&View::new(conn), &id))
            .await?;
        if unread.is_empty() {
            return Ok(());
        }
        let now = self.env.clock.now();
        let env = self.env.clone();
        let id = thread_id.clone();
        let mut placed = self
            .env
            .store
            .transact(move |tx| {
                let mut placed = Vec::new();
                for unread in unread {
                    let stopped = matches!(unread.item, OrchestrationV2TurnItem::UserMessage(_))
                        && View::new(tx.conn()).stop_reached(&id, &unread.run.id)?;
                    // Stop drops a person's steer. An unread launch result joins the held queue.
                    if stopped {
                        let events = dropped(env.ids.as_ref(), &unread, now)?;
                        tx.write(Write {
                            events,
                            ..Write::default()
                        })?;
                        continue;
                    }
                    placed.push(follow_up(&View::new(tx.conn()), &id, unread)?);
                }
                Ok(placed)
            })
            .await?;
        // Each requeue starts the queue once it commits, so earlier places go first.
        placed.sort_by_key(|follow| (follow.after_run_ordinal, follow.unread.item.item_ordinal()));
        for follow in placed {
            let message_id = follow.unread.message.id.clone();
            if let Err(error) = self.queue_again(thread_id, follow).await {
                tracing::warn!(thread = %thread_id, message = %message_id, %error, "unread steer not queued again");
            }
        }
        Ok(())
    }

    async fn queue_again(&self, thread_id: &ThreadId, follow: FollowUp) -> Result<(), Error> {
        let run_id = follow.unread.run.id.clone();
        let message_id = follow.unread.message.id.clone();
        let mut command = follow_up_command(thread_id, follow)?;
        let mut retried = false;
        let mut renamed = false;
        loop {
            match self.dispatch_boxed(command.clone()).await {
                Ok(()) => return Ok(()),
                // Only a confirmed rejection may change the id, and a retry reuses that one.
                Err(Error::CommandPreviouslyRejected { .. }) if !renamed => {
                    renamed = true;
                    command.insert(
                        "commandId".to_owned(),
                        Value::String(format!("command:unread-steer-retry:{run_id}:{message_id}")),
                    );
                }
                Err(Error::Projection { .. }) if !retried => retried = true,
                Err(error) => return Err(error),
            }
        }
    }

    fn dispatch_boxed(&self, command: Map<String, Value>) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(async move {
            let command: Command =
                serde_json::from_value(Value::Object(command)).map_err(|error| {
                    Error::StoredRecord {
                        table: "messages",
                        cause: error.to_string(),
                    }
                })?;
            self.dispatch_locked(command, DispatchOptions::default(), Waiting::default())
                .await?;
            Ok(())
        })
    }
}

fn unread_steers(view: &View<'_>, thread_id: &ThreadId) -> Result<Vec<Unread>, Error> {
    let mut found = Vec::new();
    for item in view.open_turn_items(thread_id)? {
        if !is_unread_steer(&item) {
            continue;
        }
        let Some(run_id) = item.item_run_id() else {
            continue;
        };
        let Some(run) = view.run(thread_id, run_id)? else {
            continue;
        };
        let message = match &item {
            OrchestrationV2TurnItem::UserMessage(item) => view.message(&item.message_id)?,
            // A notification row keeps the message's derived item id but not its id.
            item => view
                .bodies::<Message>(
                    "messages",
                    "SELECT body FROM messages WHERE run_id = ?1",
                    [run.id.as_str()],
                )?
                .into_iter()
                .find(|message| {
                    message.role == Role::User
                        && ids::user_turn_item(&message.id) == *item.item_id()
                }),
        };
        let Some(message) = message else {
            continue;
        };
        let active = matches!(
            run.status,
            RunStatus::Preparing | RunStatus::Starting | RunStatus::Running | RunStatus::Waiting
        );
        if message.run_id.as_ref() != Some(&run.id)
            || active
            || view.awaits_checkpoint_capture(&run)?
        {
            continue;
        }
        found.push(Unread { item, run, message });
    }
    Ok(found)
}

/// The item of a steer Stop dropped, and the notice that says so.
fn dropped(
    ids: &dyn crate::model::IdSource,
    unread: &Unread,
    now: DateTimeUtc,
) -> Result<Vec<DomainEvent>, Error> {
    let Unread { item, run, message } = unread;
    let thread_id = item.item_thread_id().clone();
    let meta = || -> Result<EventMeta, Error> {
        let id = ids.allocate(IdRequest::Event);
        let id =
            vanish_contracts::EventId::new(id.as_str()).map_err(|error| Error::Projection {
                thread_id: thread_id.clone(),
                cause: Some(error.to_string()),
            })?;
        let mut meta = EventMeta::new(id, thread_id.clone(), now)
            .run(&run.id)
            .instance(&run.provider_instance_id);
        meta.node_id = item.item_node_id().cloned();
        Ok(meta)
    };
    let mut cancelled = item.clone();
    cancelled.settle(ItemStatus::Cancelled, Some(now), now);
    let notice = OrchestrationV2TurnItem::SystemNotice(Box::new(
        OrchestrationV2TurnItemSystemNotice {
            tool_non_execution_kind: None,
            tool_surface: None,
            tool_icon: None,
            tool_source: None,
            id: ids::run_signal_turn_item(&run.id, &format!("unread-steer:{}", message.id)),
            thread_id: thread_id.clone(),
            run_id: Some(run.id.clone()),
            node_id: item.item_node_id().cloned(),
            provider_thread_id: item.item_provider_thread_id().cloned(),
            provider_turn_id: item.item_provider_turn_id().cloned(),
            native_item_ref: None,
            parent_item_id: None,
            ordinal: item.item_ordinal(),
            status: ItemStatus::Completed,
            title: Some("Steer delivery not confirmed".to_owned()),
            started_at: Some(now),
            completed_at: Some(now),
            updated_at: now,
            r#type: lit::SystemNotice,
            message: format!(
                "The agent did not confirm reading your steer before Stop. It may not have been delivered. Resend it if needed: \"{}\"",
                message.text
            ),
            level: None,
            mcp_sign_in: None,
        },
    ));
    Ok(vec![
        meta()?.event(EventBody::TurnItemUpdated(Box::new(cancelled))),
        meta()?.event(EventBody::TurnItemUpdated(Box::new(notice))),
    ])
}

/// Where the message goes in the queue. Its first steer effect recorded which runs were queued
/// before it was sent; a promoted message also stays behind only the runs queued before its own.
fn follow_up(view: &View<'_>, thread_id: &ThreadId, unread: Unread) -> Result<FollowUp, Error> {
    let steer = reads::first_steers(
        view.conn(),
        thread_id,
        std::slice::from_ref(&unread.message.id),
    )?
    .into_iter()
    .next()
    .and_then(|effect| match effect.request {
        EffectRequest::ProviderTurnSteer {
            model_selection,
            steer_follow_up_after_run_ordinal,
            ..
        } => Some((model_selection, steer_follow_up_after_run_ordinal)),
        _ => None,
    });
    let last: Option<u64> = view
        .conn()
        .prepare_cached("SELECT MAX(ordinal) FROM runs WHERE thread_id = ?1")?
        .query_row([thread_id.as_str()], |row| row.get::<_, Option<i64>>(0))?
        .map(i64::cast_unsigned);
    let own: Option<u64> = view
        .conn()
        .prepare_cached(
            "SELECT MIN(ordinal) FROM runs
             WHERE thread_id = ?1 AND json_extract(body, '$.userMessageId') = ?2",
        )?
        .query_row([thread_id.as_str(), unread.message.id.as_str()], |row| {
            row.get::<_, Option<i64>>(0)
        })?
        .map(i64::cast_unsigned);
    let mut after = steer
        .as_ref()
        .and_then(|(_, after)| *after)
        .or(last)
        .unwrap_or(0);
    if let Some(own) = own {
        after = after.min(own.saturating_sub(1));
    }
    let message = &unread.message;
    let launch = message.creation_source == OrchestrationV2CreationSource::Server
        && matches!(
            message.notification.as_ref().map(|notification| &notification.source),
            Some(OrchestrationV2NotificationSource::System(source))
                if source.launched_thread_id.is_some()
        );
    let model_selection = if message.follows_thread_selection.is_some() || launch {
        None
    } else {
        let selection = steer.and_then(|(selection, _)| selection).map_or_else(
            || unread.run.model_selection.clone(),
            |selection| *selection,
        );
        Some(json!(selection))
    };
    Ok(FollowUp {
        unread,
        model_selection,
        after_run_ordinal: after,
    })
}

fn follow_up_command(thread_id: &ThreadId, follow: FollowUp) -> Result<Map<String, Value>, Error> {
    let FollowUp {
        unread: Unread { run, message, .. },
        model_selection,
        after_run_ordinal,
    } = follow;
    let mut command = Map::new();
    let mut set = |key: &str, value: Value| {
        command.insert(key.to_owned(), value);
    };
    set("type", json!("message.dispatch"));
    set(
        "commandId",
        json!(format!("command:unread-steer:{}:{}", run.id, message.id)),
    );
    set("threadId", json!(thread_id));
    set("messageId", json!(message.id));
    set("steerFollowUpOfRunId", json!(run.id));
    set("steerFollowUpAfterRunOrdinal", json!(after_run_ordinal));
    if let Some(selection) = model_selection {
        set("modelSelection", selection);
    }
    set("text", json!(message.text));
    // The message's own optional fields go on as they are stored.
    let stored = serde_json::to_value(&message).map_err(|error| Error::StoredRecord {
        table: "messages",
        cause: error.to_string(),
    })?;
    for key in [
        "context",
        "attachments",
        "delegatedCompletion",
        "notification",
        "createdBy",
        "creationSource",
        "scheduledTaskId",
        "senderThreadId",
        "linkedSender",
    ] {
        if let Some(value) = stored.get(key).filter(|value| !value.is_null()) {
            set(key, value.clone());
        }
    }
    set("dispatchMode", json!({ "type": "queue_after_active" }));
    Ok(command)
}
