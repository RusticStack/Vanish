//! The history handoffs a turn start makes: for the runs a resumed session missed, for a session
//! that replaced a lost one, and for a portable fork.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde_json::{Value, json};
use vanish_contracts::{
    ChatAttachment, ContextTransferId, MessageId, OrchestrationV2ContextHandoff,
    OrchestrationV2ContextTransfer, OrchestrationV2ConversationMessage,
    OrchestrationV2ProviderThread, OrchestrationV2ProviderTurn, OrchestrationV2Run,
    OrchestrationV2TurnItem, RunId,
};

use crate::decide::handoff::history::{BudgetInput, handoff_budget};
use crate::decide::handoff::reads::{HistoryItem, ReadMode, history_items};
use crate::decide::handoff::{
    Prepare, covered_ordinals, fork_history_items, inherited_history_items, provider_handoff,
};
use crate::decide::items::TurnItemExt as _;
use crate::decide::thread_state::provider_turn_for_run;
use crate::decide::view::View;
use crate::model::{DomainEvent, Error, EventBody, IdRequest};
use crate::store::reads;

use super::super::Effects;
use super::super::checkpoint::record;
use super::super::delivery::{self, wire};
use super::super::start_context::{self, Native, after_run_rows, signal_item_id};
use super::Start;

/// The handoff of the runs a resumed session never got, and their files.
#[derive(Default)]
pub(super) struct Retry {
    pub handoff: Option<OrchestrationV2ContextHandoff>,
    pub attachments: Vec<ChatAttachment>,
}

/// The records that move a turn to a fresh session.
#[derive(Default)]
pub(super) struct Recovery {
    pub handoff: Option<OrchestrationV2ContextHandoff>,
    /// The row that shows it, committed with the running write.
    pub item: Option<OrchestrationV2TurnItem>,
    pub events: Vec<DomainEvent>,
}

/// Where a native fork comes from.
pub(super) struct ForkSource {
    pub runs: Vec<OrchestrationV2Run>,
    pub run: OrchestrationV2Run,
    pub provider_thread: OrchestrationV2ProviderThread,
    pub turn: Option<OrchestrationV2ProviderTurn>,
    /// Rolled-back turns are no longer in the source conversation, so they cannot bound a fork.
    pub kept_turns: Vec<OrchestrationV2ProviderTurn>,
    pub message: Option<OrchestrationV2ConversationMessage>,
}

/// Puts the prompt's added references into its history row, so the handoff keeps the item ids.
fn with_prompt_reference(items: &mut [HistoryItem], reference: Option<&(MessageId, String)>) {
    let Some((message_id, text)) = reference else {
        return;
    };
    for item in items {
        if let HistoryItem::Item(item) = item
            && let OrchestrationV2TurnItem::UserMessage(message) = item.as_mut()
            && &message.message_id == message_id
        {
            message.text.clone_from(text);
        }
    }
}

impl Effects {
    /// `prepareRetryHandoff`. `fell_back`: the whole thread is summarized already.
    pub(super) async fn retry_handoff(
        &self,
        start: &Start,
        target: &OrchestrationV2ProviderThread,
        fell_back: bool,
    ) -> Result<Retry, Error> {
        let loaded = Arc::clone(&start.loaded);
        let native = Native::of(&loaded, target);
        let reference = start.prompt_reference.clone();
        let ids = Arc::clone(&self.inner.env.ids);
        let now = self.inner.env.clock.now();
        // The summary already covers every earlier run in order; a retry copy after it would
        // rank older missed requests as the newest history. A rewound handoff ends at the
        // failed predecessor, so later runs still need it.
        let covered_already = fell_back && start.rewound.is_none();
        self.inner
            .env
            .store
            .read(move |conn| {
                let mut missed = start_context::missed_history(conn, &loaded.thread.id, &native)?;
                let by_id: HashMap<&RunId, &OrchestrationV2Run> =
                    loaded.runs.iter().map(|run| (&run.id, run)).collect();
                let missed_ids: HashSet<&RunId> =
                    native.missed_runs.iter().map(|run| &run.id).collect();
                // History is text only, so missed images ride on prompts until a later run's is
                // accepted. A slash command carries none.
                let mut last_prompt = 0;
                for attempt in &native.accepted_attempts {
                    if missed_ids.contains(&attempt.run_id) {
                        continue;
                    }
                    let Some(source) = by_id.get(&attempt.run_id) else {
                        continue;
                    };
                    if source.ordinal <= last_prompt {
                        continue;
                    }
                    let request = reads::message(conn, &source.user_message_id)?;
                    if !request.is_some_and(|request| start_context::is_slash_request(&request)) {
                        last_prompt = source.ordinal;
                    }
                }
                let attachments = start_context::request_attachments(
                    missed.iter().filter_map(HistoryItem::item),
                    |run| by_id.get(run).map_or(0, |run| run.ordinal) > last_prompt,
                );
                let (Some(first), Some(last)) =
                    (native.missed_runs.first(), native.missed_runs.last())
                else {
                    return Ok(Retry {
                        handoff: None,
                        attachments,
                    });
                };
                let handoff = if missed.is_empty() || covered_already {
                    None
                } else {
                    with_prompt_reference(&mut missed, reference.as_ref());
                    let run = &loaded.run;
                    let prepare = Prepare {
                        thread_id: &loaded.thread.id,
                        run_id: &run.id,
                        to_provider_thread_id: &loaded.provider_thread.id,
                        to_instance: &run.provider_instance_id,
                        now,
                    };
                    Some(provider_handoff(
                        ids.as_ref(),
                        &prepare,
                        None,
                        None,
                        vec![loaded.provider_thread.id.clone()],
                        &run.provider_instance_id,
                        (first.ordinal, last.ordinal),
                        record(Value::from("delta_since_target_last_seen"))?,
                        &missed,
                        &loaded.runs,
                    )?)
                };
                Ok(Retry {
                    handoff,
                    attachments,
                })
            })
            .await
    }

    /// `recoveryRecords`: the summary handoff, its transfer and the row showing it.
    pub(super) async fn recovery(&self, start: &Start) -> Result<Recovery, Error> {
        if let Some(rewound) = &start.rewound {
            return Ok(Recovery {
                handoff: Some(rewound.clone()),
                ..Recovery::default()
            });
        }
        let Some((handoff, transfer_id)) = self.recovery_handoff(start).await? else {
            return Ok(Recovery::default());
        };
        let loaded = &start.loaded;
        let (run, thread) = (&loaded.run, &loaded.provider_thread);
        let now = self.inner.env.clock.now();
        let previous = loaded.runs.iter().rev().find(|other| {
            other.provider_thread_id.as_ref() == Some(&thread.id)
                && other.ordinal < run.ordinal
                && other.started_at.is_some()
        });
        // Stable per run, so a retried start reuses the reserved position.
        let item: OrchestrationV2TurnItem = record(json!({
            "id": signal_item_id(&run.id, "resume-fallback-handoff"),
            "threadId": loaded.thread.id,
            "runId": run.id,
            "nodeId": loaded.root.id,
            "providerThreadId": thread.id,
            "providerTurnId": null,
            "nativeItemRef": null,
            "parentItemId": null,
            "ordinal": after_run_rows(&loaded.run_items, &run.id),
            "status": "completed",
            "title": "Recovered context",
            "startedAt": now,
            "completedAt": now,
            "updatedAt": now,
            "type": "handoff",
            "contextHandoffId": handoff.id,
            "fromProviderThreadIds": handoff.from_provider_thread_ids,
            "toProviderThreadId": handoff.to_provider_thread_id,
            "fromProviderInstanceIds": [thread.provider_instance_id],
            "toProviderInstanceId": run.provider_instance_id,
            "fromModelSelections": previous.map(|run| vec![&run.model_selection]).unwrap_or_default(),
            "toModel": run.model_selection.model,
            "strategy": handoff.strategy,
            "summary": handoff.summary_text,
        }))?;
        let transfer: OrchestrationV2ContextTransfer = record(json!({
            "id": transfer_id,
            "type": "provider_handoff",
            "sourceThreadId": loaded.thread.id,
            "targetThreadId": loaded.thread.id,
            "sourcePoint": { "threadId": loaded.thread.id },
            "basePoint": null,
            "sourceProviderInstanceId": thread.provider_instance_id,
            "targetProviderInstanceId": run.provider_instance_id,
            "targetRunId": run.id,
            "status": "resolved_portable",
            "resolution": { "strategy": "portable_context", "contextHandoffId": handoff.id },
            "createdBy": "system",
            "error": null,
            "createdAt": now,
            "updatedAt": now,
            "consumedAt": null,
        }))?;
        let events = vec![
            self.run_event(
                start,
                EventBody::ContextHandoffUpdated(Box::new(handoff.clone())),
            )?,
            self.run_event(start, EventBody::ContextTransferUpdated(Box::new(transfer)))?,
        ];
        Ok(Recovery {
            handoff: Some(handoff),
            item: Some(item),
            events,
        })
    }

    /// A summary of the whole thread since its last context boundary.
    async fn recovery_handoff(
        &self,
        start: &Start,
    ) -> Result<Option<(OrchestrationV2ContextHandoff, ContextTransferId)>, Error> {
        let loaded = Arc::clone(&start.loaded);
        let reference = start.prompt_reference.clone();
        let ids = Arc::clone(&self.inner.env.ids);
        let now = self.inner.env.clock.now();
        self.inner
            .env
            .store
            .read(move |conn| {
                let boundary = loaded.boundary();
                let from = boundary.max(1);
                let run = &loaded.run;
                // One predicate feeds the stored range and the item filter, so coverage cannot
                // claim a run the filter leaves out.
                let mut included: Vec<Option<RunId>> = Vec::new();
                let mut to = from;
                for source in &loaded.runs {
                    if source.ordinal >= boundary
                        && source.ordinal < run.ordinal
                        && wire(&source.status) != "rolled_back"
                    {
                        included.push(Some(source.id.clone()));
                        to = to.max(source.ordinal);
                    }
                }
                let mut items = Vec::new();
                if boundary == 0 {
                    items = inherited_history_items(&View::new(conn), &loaded.thread)?;
                    included.push(None);
                }
                let mut own: Vec<HistoryItem> =
                    history_items(conn, &loaded.thread.id, Some(&included), ReadMode::Switch)?
                        .into_iter()
                        .filter(|item| !matches!(item, HistoryItem::Skipped { .. }))
                        .collect();
                with_prompt_reference(&mut own, reference.as_ref());
                items.append(&mut own);
                // Rolling back every earlier run leaves nothing to carry over.
                if items.is_empty() {
                    return Ok(None);
                }
                let thread_id = &loaded.thread.id;
                let transfer_id = ids.allocate(IdRequest::ContextTransfer {
                    source_thread_id: thread_id,
                    target_thread_id: thread_id,
                    transfer_type: "provider_resume_fallback",
                });
                let transfer_id: ContextTransferId = record(Value::from(transfer_id))?;
                let prepare = Prepare {
                    thread_id,
                    run_id: &run.id,
                    to_provider_thread_id: &loaded.provider_thread.id,
                    to_instance: &run.provider_instance_id,
                    now,
                };
                let handoff = provider_handoff(
                    ids.as_ref(),
                    &prepare,
                    None,
                    Some(transfer_id.clone()),
                    vec![loaded.provider_thread.id.clone()],
                    &loaded.provider_thread.provider_instance_id,
                    (from, to),
                    record(Value::from("full_thread_summary"))?,
                    &items,
                    &loaded.runs,
                )?;
                Ok(Some((handoff, transfer_id)))
            })
            .await
    }

    /// The bytes of history that fit in the target thread.
    pub(super) async fn budget(
        &self,
        start: &Start,
        target: &OrchestrationV2ProviderThread,
        attachments: &[ChatAttachment],
    ) -> Result<u64, Error> {
        let loaded = Arc::clone(&start.loaded);
        let mut target = target.clone();
        let measured = delivery::latest_native_usage(
            &loaded.provider_thread,
            &loaded.runs,
            &loaded.attempts,
            &loaded.turns,
        )?;
        let selection =
            start_context::previous_selection(&loaded, measured.as_ref().map(|found| found.1));
        let same_selection =
            selection.is_none_or(|selection| *selection == loaded.run.model_selection);
        let thread_usage = target
            .context_usage
            .clone()
            .or_else(|| loaded.provider_thread.context_usage.clone());
        let previous = match measured {
            Some((usage, _)) => match thread_usage {
                Some(mut kept) => {
                    kept.used_tokens = usage.used_tokens;
                    kept.max_tokens = usage.max_tokens.or(kept.max_tokens);
                    Some(kept)
                }
                None => Some(usage),
            },
            None => thread_usage,
        };
        let native = Native::of(&loaded, &target);
        let usage =
            delivery::usage_for_handoff(native.same_thread, same_selection, previous.clone())?;
        let window = usage
            .is_some()
            .then(|| previous.and_then(|usage| usage.max_tokens))
            .flatten()
            .or_else(|| {
                same_selection
                    .then(|| target.context_usage.as_ref()?.max_tokens)
                    .flatten()
            });
        target.context_usage = usage;
        let user_text = start.budget_text.clone();
        let mut attachments_of_prompt = start.attachments.clone();
        attachments_of_prompt.extend_from_slice(attachments);
        self.inner
            .env
            .store
            .read(move |conn| {
                let estimate = if target.context_usage.is_none() {
                    start_context::native_context_estimate(conn, &loaded, &native, &target)?
                } else {
                    0
                };
                Ok(handoff_budget(&BudgetInput {
                    token_cap: delivery::token_cap(),
                    user_text: &user_text,
                    attachments: &attachments_of_prompt,
                    provider_thread: &target,
                    native_context_estimate: estimate,
                    model_context_window: window,
                }))
            })
            .await
    }

    pub(super) async fn fork_source(
        &self,
        transfer: &OrchestrationV2ContextTransfer,
    ) -> Result<Option<Arc<ForkSource>>, Error> {
        let thread_id = transfer.source_thread_id.clone();
        let run_id = transfer.source_point.run_id.clone();
        self.inner
            .env
            .store
            .read(move |conn| {
                let runs = reads::runs(conn, &thread_id)?;
                let Some(run) = runs
                    .iter()
                    .find(|run| Some(&run.id) == run_id.as_ref())
                    .cloned()
                else {
                    return Ok(None);
                };
                let provider_thread = match &run.provider_thread_id {
                    Some(id) => reads::provider_thread(conn, id)?,
                    None => None,
                };
                let Some(provider_thread) = provider_thread else {
                    return Ok(None);
                };
                let attempts = reads::run_attempts(conn, &thread_id)?;
                let turns = reads::provider_turns(conn, &thread_id)?;
                let turn = provider_turn_for_run(&turns, &attempts, &run).cloned();
                let rolled_back: HashSet<_> = attempts
                    .iter()
                    .filter(|attempt| {
                        runs.iter().any(|run| {
                            run.id == attempt.run_id && wire(&run.status) == "rolled_back"
                        })
                    })
                    .map(|attempt| &attempt.id)
                    .collect();
                let kept_turns = turns
                    .iter()
                    .filter(|turn| {
                        turn.run_attempt_id
                            .as_ref()
                            .is_none_or(|id| !rolled_back.contains(id))
                    })
                    .cloned()
                    .collect();
                let message = reads::message(conn, &run.user_message_id)?;
                Ok(Some(Arc::new(ForkSource {
                    runs,
                    run,
                    provider_thread,
                    turn,
                    kept_turns,
                    message,
                })))
            })
            .await
    }

    pub(super) async fn fork_handoff(
        &self,
        start: &Start,
        transfer: &OrchestrationV2ContextTransfer,
        source: &Arc<ForkSource>,
    ) -> Result<OrchestrationV2ContextHandoff, Error> {
        let loaded = Arc::clone(&start.loaded);
        let source = Arc::clone(source);
        let ids = Arc::clone(&self.inner.env.ids);
        let now = self.inner.env.clock.now();
        let transfer_id = transfer.id.clone();
        let source_thread = transfer.source_thread_id.clone();
        self.inner
            .env
            .store
            .read(move |conn| {
                let items = fork_history_items(
                    &View::new(conn),
                    &source_thread,
                    &source.run,
                    &loaded.thread,
                )?;
                let covered = covered_ordinals(
                    &source.runs,
                    items.iter().map(|item| match item {
                        HistoryItem::Item(item) => item.item_run_id(),
                        HistoryItem::Unread { run_id, .. } => run_id.as_ref(),
                        HistoryItem::Skipped { .. } => None,
                    }),
                );
                let run = &loaded.run;
                let prepare = Prepare {
                    thread_id: &loaded.thread.id,
                    run_id: &run.id,
                    to_provider_thread_id: &loaded.provider_thread.id,
                    to_instance: &run.provider_instance_id,
                    now,
                };
                provider_handoff(
                    ids.as_ref(),
                    &prepare,
                    None,
                    Some(transfer_id),
                    vec![source.provider_thread.id.clone()],
                    &source.run.provider_instance_id,
                    covered,
                    record(Value::from("full_thread_summary"))?,
                    &items,
                    &source.runs,
                )
            })
            .await
    }

    /// The handoff and resolved transfer of a fork that became a portable one.
    pub(super) async fn write_portable_fork(
        &self,
        start: &Start,
        transfer: &OrchestrationV2ContextTransfer,
        handoff: &OrchestrationV2ContextHandoff,
        failure: Option<String>,
    ) -> Result<(), Error> {
        let loaded = &start.loaded;
        let run = &loaded.run;
        let now = self.inner.env.clock.now();
        let mut resolved = transfer.clone();
        resolved.target_provider_instance_id = Some(run.provider_instance_id.clone());
        resolved.status = record(Value::from("resolved_portable"))?;
        resolved.resolution = Some(record(
            json!({ "strategy": "portable_context", "contextHandoffId": handoff.id }),
        )?);
        resolved.error = None;
        resolved.updated_at = now;
        let mut events = vec![
            self.run_event(
                start,
                EventBody::ContextHandoffUpdated(Box::new(handoff.clone())),
            )?,
            self.run_event(start, EventBody::ContextTransferUpdated(Box::new(resolved)))?,
        ];
        if let Some(failure) = failure {
            let notice: OrchestrationV2TurnItem = record(json!({
                "id": signal_item_id(&run.id, "native-fork-fallback"),
                "threadId": loaded.thread.id,
                "runId": run.id,
                "nodeId": loaded.root.id,
                "providerThreadId": loaded.provider_thread.id,
                "providerTurnId": null,
                "nativeItemRef": null,
                "parentItemId": null,
                "ordinal": after_run_rows(&loaded.run_items, &run.id),
                "status": "completed",
                "title": "Native fork failed",
                "startedAt": now,
                "completedAt": now,
                "updatedAt": now,
                "type": "system_notice",
                "message": format!("Could not fork the source conversation natively ({failure}). Started a fresh session with its history."),
            }))?;
            events.push(self.run_event(start, EventBody::TurnItemUpdated(Box::new(notice)))?);
        }
        self.write_events(events).await
    }

    /// An event of the starting run.
    pub(super) fn run_event(&self, start: &Start, body: EventBody) -> Result<DomainEvent, Error> {
        let run = &start.loaded.run;
        let mut meta = self.meta(&run.thread_id)?;
        meta.run_id = Some(run.id.clone());
        meta.provider_instance_id = Some(run.provider_instance_id.clone());
        Ok(meta.event(body))
    }
}
