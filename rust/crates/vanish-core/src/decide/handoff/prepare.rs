//! Building the handoff records (today's `ContextHandoffService.ts`).

use std::borrow::Cow;
use std::collections::BTreeSet;

use indexmap::IndexMap;
use vanish_contracts::{
    ComposerContextRecord, ContextHandoffId, ContextTransferId, DateTimeUtc,
    OrchestrationV2ContextHandoff as Handoff,
    OrchestrationV2ContextHandoffCoveredRunOrdinals as Covered,
    OrchestrationV2ContextHandoffHistory as History,
    OrchestrationV2ContextHandoffHistoryOmittedRunsItem as OmittedRun,
    OrchestrationV2ContextHandoffStatus as Status,
    OrchestrationV2ContextHandoffStrategy as Strategy, OrchestrationV2Run, OrchestrationV2TurnItem,
    ProviderInstanceId, ProviderThreadId, RunId, ThreadId,
};

use super::super::PlanBuilder;
use super::super::items::TurnItemExt;
use super::super::text::{collapse_whitespace, grapheme_prefix, utf16_len};
use super::history::{
    DEFAULT_HANDOFF_TOKEN_CAP, SelectInput, handoff_byte_cap, handoff_coverage, historical_message,
    limit_command_output, render_history, select_history,
};
use super::reads::HistoryItem;
use crate::model::{Error, IdRequest, IdSource};

/// What every handoff of one run has in common.
pub(crate) struct Prepare<'a> {
    /// The thread the run belongs to.
    pub thread_id: &'a ThreadId,
    pub run_id: &'a RunId,
    pub to_provider_thread_id: &'a ProviderThreadId,
    pub to_instance: &'a ProviderInstanceId,
    pub now: DateTimeUtc,
}

fn budget() -> u64 {
    handoff_byte_cap(DEFAULT_HANDOFF_TOKEN_CAP)
}

fn record(
    ids: &dyn IdSource,
    prepare: &Prepare<'_>,
    from_instance: &ProviderInstanceId,
    transfer_id: Option<ContextTransferId>,
    covered: (u64, u64),
    strategy: Strategy,
) -> Result<Handoff, Error> {
    let id = ids.allocate(IdRequest::ContextHandoff {
        thread_id: prepare.thread_id,
        from_provider_instance_id: from_instance,
        to_provider_instance_id: prepare.to_instance,
    });
    Ok(Handoff {
        id: ContextHandoffId::new(id).map_err(|error| Error::Projection {
            thread_id: prepare.thread_id.clone(),
            cause: Some(error.to_string()),
        })?,
        transfer_id: Some(transfer_id),
        thread_id: prepare.thread_id.clone(),
        target_run_id: prepare.run_id.clone(),
        from_provider_thread_ids: Vec::new(),
        to_provider_thread_id: prepare.to_provider_thread_id.clone(),
        covered_run_ordinals: Covered {
            from: covered.0,
            to: covered.1,
        },
        strategy,
        status: Status::Ready,
        summary_message_id: None,
        summary_text: String::new(),
        history: None,
        delivery: None,
        body_omitted: None,
        detail_in_turn_item: None,
        created_by_provider_instance_id: None,
        created_at: prepare.now,
        updated_at: prepare.now,
    })
}

fn coverage<'a>(
    thread_id: &ThreadId,
    covered: (u64, u64),
    mut ids: impl DoubleEndedIterator<Item = &'a str>,
) -> String {
    let first = ids.next();
    let last = ids.next_back().or(first);
    handoff_coverage(thread_id.as_str(), covered.0, covered.1, first, last)
}

/// The history of another provider's runs, for a switch or a portable fork. `source_thread_id`
/// is the thread that shows the items, when the run's thread does not (a side chat's parent).
/// Turn start uses it too, for the runs a resumed thread missed.
#[allow(clippy::too_many_arguments)]
pub(crate) fn provider_handoff(
    ids: &dyn IdSource,
    prepare: &Prepare<'_>,
    source_thread_id: Option<&ThreadId>,
    transfer_id: Option<ContextTransferId>,
    from_provider_thread_ids: Vec<ProviderThreadId>,
    from_instance: &ProviderInstanceId,
    covered: (u64, u64),
    strategy: Strategy,
    items: &[HistoryItem],
    runs: &[OrchestrationV2Run],
) -> Result<Handoff, Error> {
    let mut handoff = record(ids, prepare, from_instance, transfer_id, covered, strategy)?;
    // Items come oldest first, so the last one of a run sets how far its unread rows reach.
    let mut omitted_runs: IndexMap<&RunId, u64> = IndexMap::new();
    let mut unread = 0;
    for item in items {
        if let HistoryItem::Unread {
            run_id, ordinal, ..
        } = item
        {
            unread += 1;
            if let Some(run_id) = run_id {
                omitted_runs.insert(run_id, *ordinal);
            }
        }
    }
    let coverage = coverage(
        source_thread_id.unwrap_or(prepare.thread_id),
        covered,
        items.iter().map(|item| item.id().as_str()),
    );
    let messages = items
        .iter()
        .filter_map(HistoryItem::item)
        .filter_map(|item| {
            let item = with_context_sources(item);
            let mut message = historical_message(&limit_command_output(&item))?;
            let run = item
                .item_run_id()
                .and_then(|id| runs.iter().find(|run| &run.id == id));
            if let Some(run) = run {
                message.run_status = Some(run.status.as_str().to_owned());
                if run.usage_limit_continuation_of_run_id.is_some()
                    && matches!(item.as_ref(), OrchestrationV2TurnItem::UserMessage(user)
                        if user.message_id == run.user_message_id)
                {
                    message.usage_limit_resume = Some(true);
                }
            }
            Some(message)
        })
        .collect();
    let selected = select_history(SelectInput {
        messages,
        coverage: &coverage,
        omitted_items: unread,
        omitted_item_ids: &[],
        budget: budget(),
    });
    handoff.from_provider_thread_ids = from_provider_thread_ids;
    handoff.summary_text = render_history(&selected.messages, &selected.context);
    handoff.history = Some(History {
        messages: selected.messages,
        coverage,
        omitted_items: selected.omitted_items,
        omitted_item_ids: Some(selected.omitted_item_ids),
        omitted_runs: (!omitted_runs.is_empty()).then(|| {
            omitted_runs
                .into_iter()
                .map(|(run_id, ordinal)| OmittedRun {
                    run_id: run_id.clone(),
                    through_ordinal: ordinal as f64,
                })
                .collect()
        }),
    });
    Ok(handoff)
}

fn delta_line(item: &OrchestrationV2TurnItem) -> Option<String> {
    use OrchestrationV2TurnItem as Item;
    let compact = |text: &str| {
        let text = collapse_whitespace(text);
        if utf16_len(&text) <= 240 {
            text
        } else {
            format!("{}...", grapheme_prefix(&text, 237))
        }
    };
    Some(match item {
        Item::UserMessage(message) => format!("- User: {}", compact(&message.text)),
        Item::AssistantMessage(message) => format!("- Assistant: {}", compact(&message.text)),
        Item::CommandExecution(command) => format!("- Command: {}", compact(&command.input)),
        Item::FileChange(change) => {
            let paths = match change.changes.as_deref() {
                Some(changes) if !changes.is_empty() => changes
                    .iter()
                    .map(|change| change.path.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
                _ => change.file_name.clone(),
            };
            format!("- File change: {}", compact(&paths))
        }
        Item::Checkpoint(checkpoint) => format!("- Checkpoint: {} files", checkpoint.files.len()),
        Item::Handoff(handoff) => format!(
            "- Handoff: {}",
            compact(
                handoff
                    .summary
                    .as_deref()
                    .unwrap_or_else(|| handoff.strategy.as_str())
            )
        ),
        _ => return None,
    })
}

/// What a fork did, for the thread it is merged back into.
#[allow(clippy::too_many_arguments)]
pub(super) fn fork_delta(
    plan: &PlanBuilder<'_>,
    prepare: &Prepare<'_>,
    source_thread_id: &ThreadId,
    transfer_id: ContextTransferId,
    from_provider_thread_id: &ProviderThreadId,
    from_instance: &ProviderInstanceId,
    covered: (u64, u64),
    delta_items: &[&OrchestrationV2TurnItem],
) -> Result<Handoff, Error> {
    let mut handoff = record(
        plan.decision().ids,
        prepare,
        from_instance,
        Some(transfer_id),
        covered,
        Strategy::ForkDeltaSummary,
    )?;
    let coverage = coverage(
        source_thread_id,
        covered,
        delta_items.iter().map(|item| item.item_id().as_str()),
    );
    let messages = delta_items
        .iter()
        .filter_map(|item| historical_message(&limit_command_output(&with_context_sources(item))))
        .collect();
    let selected = select_history(SelectInput {
        messages,
        coverage: &coverage,
        omitted_items: 0,
        omitted_item_ids: &[],
        budget: budget(),
    });
    let mut lines: Vec<String> = delta_items
        .iter()
        .filter_map(|item| delta_line(item))
        .collect();
    if lines.is_empty() {
        lines.push("- No user-visible delta items.".to_owned());
    }
    handoff.from_provider_thread_ids = vec![from_provider_thread_id.clone()];
    handoff.summary_text = format!(
        "Merge-back context from forked conversation.\nSource thread: {}\nTarget thread: {}\nCovered fork runs: {}-{}\n\nFork delta:\n{}",
        source_thread_id.as_str(),
        prepare.thread_id.as_str(),
        covered.0,
        covered.1,
        lines.join("\n")
    );
    handoff.history = Some(History {
        messages: selected.messages,
        coverage,
        omitted_items: selected.omitted_items,
        omitted_item_ids: Some(selected.omitted_item_ids),
        omitted_runs: None,
    });
    Ok(handoff)
}

const SIDE_CHAT_CONTEXT_MAX_CHARS: usize = 8_000;
const SIDE_CHAT_DIGEST_PAGE_SIZE: usize = 32;
/// The item types [`delta_line`] renders.
pub(super) const SIDE_CHAT_DIGEST_TYPES: [&str; 6] = [
    "user_message",
    "assistant_message",
    "command_execution",
    "file_change",
    "checkpoint",
    "handoff",
];

/// One line of the parent's activity, and the run it is from.
pub(super) struct DigestLine {
    pub run_id: Option<RunId>,
    pub line: String,
}

/// The digest lines of the parent's visible items, oldest first. `page` returns the newest items
/// before a position; reading stops once the lines fill the cap, so older history is never read.
pub(super) fn side_chat_digest(
    mut page: impl FnMut(
        usize,
        Option<&OrchestrationV2TurnItem>,
    ) -> Result<Vec<OrchestrationV2TurnItem>, Error>,
    visible: impl Fn(&[OrchestrationV2TurnItem]) -> BTreeSet<String>,
) -> Result<Vec<DigestLine>, Error> {
    let mut lines = Vec::new();
    let mut size = 0;
    let mut before: Option<OrchestrationV2TurnItem> = None;
    loop {
        let items = page(SIDE_CHAT_DIGEST_PAGE_SIZE, before.as_ref())?;
        let shown = visible(&items);
        for item in &items {
            if !shown.contains(item.item_id().as_str()) {
                continue;
            }
            let Some(line) = delta_line(item) else {
                continue;
            };
            size += utf16_len(&line) + 1;
            lines.push(DigestLine {
                run_id: item.item_run_id().cloned(),
                line,
            });
            // The line that crosses the cap stays in, so the formatter still reports the cut.
            if size >= SIDE_CHAT_CONTEXT_MAX_CHARS {
                lines.reverse();
                return Ok(lines);
            }
        }
        if items.len() < SIDE_CHAT_DIGEST_PAGE_SIZE {
            lines.reverse();
            return Ok(lines);
        }
        before = items.into_iter().next_back();
    }
}

/// What a side chat reads before its first turn: how to behave and what the main thread did since.
fn side_chat_text(parent_thread_id: &ThreadId, digest: &[String]) -> String {
    const FRAMING: &str = "You are in a side chat beside the main thread. The main thread may still be running in the same worktree. Answer the user's questions; do not continue or redo the main thread's task.";
    const HEADER: &str = "Main thread activity since this side chat's starting point:";
    const TRUNCATED: &str = "- Earlier items truncated.";
    let footer = format!(
        "Use vanish_thread_read on thread {} to see the main thread's live state.",
        parent_thread_id.as_str()
    );
    // The cap covers the whole block, so the fixed lines are reserved before any digest line.
    let fixed = [FRAMING, "", HEADER, TRUNCATED, "", footer.as_str()].join("\n");
    let mut remaining = SIDE_CHAT_CONTEXT_MAX_CHARS.saturating_sub(utf16_len(&fixed));
    let mut kept: Vec<&str> = Vec::new();
    let mut omitted = false;
    for line in digest.iter().rev() {
        let cost = utf16_len(line) + 1;
        if cost > remaining {
            omitted = true;
            break;
        }
        kept.push(line);
        remaining -= cost;
    }
    kept.reverse();
    let mut lines = vec![FRAMING];
    if !kept.is_empty() {
        lines.extend(["", HEADER]);
        if omitted {
            lines.push(TRUNCATED);
        }
        lines.extend(kept);
    }
    lines.extend(["", &footer]);
    lines.join("\n")
}

/// The parent's activity after the fork point, put before a side chat's first turn.
#[allow(clippy::too_many_arguments)]
pub(super) fn side_chat_context(
    plan: &PlanBuilder<'_>,
    prepare: &Prepare<'_>,
    parent_thread_id: &ThreadId,
    transfer_id: ContextTransferId,
    from_instance: &ProviderInstanceId,
    covered: (u64, u64),
    parent_items: &[&OrchestrationV2TurnItem],
    digest: &[DigestLine],
) -> Result<Handoff, Error> {
    let mut handoff = record(
        plan.decision().ids,
        prepare,
        from_instance,
        Some(transfer_id),
        covered,
        Strategy::ManualContext,
    )?;
    let lines: Vec<String> = parent_items
        .iter()
        .filter_map(|item| delta_line(item))
        .chain(digest.iter().map(|entry| entry.line.clone()))
        .collect();
    handoff.summary_text = side_chat_text(parent_thread_id, &lines);
    Ok(handoff)
}

/// The conversation an imported thread brought with it, for its first turn here.
pub(super) fn imported_history(
    plan: &PlanBuilder<'_>,
    prepare: &Prepare<'_>,
    items: &[HistoryItem],
) -> Result<Handoff, Error> {
    let from = ProviderInstanceId::new("legacy").map_err(|error| Error::Projection {
        thread_id: prepare.thread_id.clone(),
        cause: Some(error.to_string()),
    })?;
    let mut handoff = record(
        plan.decision().ids,
        prepare,
        &from,
        None,
        (1, 1),
        Strategy::ManualContext,
    )?;
    let coverage = coverage(
        prepare.thread_id,
        (1, 1),
        items.iter().map(|item| item.id().as_str()),
    );
    let messages = items
        .iter()
        .filter_map(HistoryItem::item)
        .filter_map(|item| historical_message(&limit_command_output(item)))
        .collect();
    let selected = select_history(SelectInput {
        messages,
        coverage: &coverage,
        omitted_items: 0,
        omitted_item_ids: &[],
        budget: budget(),
    });
    handoff.summary_text = imported_summary(items);
    handoff.history = Some(History {
        messages: selected.messages,
        coverage,
        omitted_items: selected.omitted_items,
        omitted_item_ids: Some(selected.omitted_item_ids),
        omitted_runs: None,
    });
    Ok(handoff)
}

fn imported_summary(items: &[HistoryItem]) -> String {
    const HEADER: &str = "Imported conversation history from before this thread ran here. Use it as context; do not repeat it unless the user asks.";
    const MAX_CHARS: usize = 32_000;
    let sections = items
        .iter()
        .filter_map(HistoryItem::item)
        .filter_map(|item| match item {
            OrchestrationV2TurnItem::UserMessage(message) => Some(("User", &message.text)),
            OrchestrationV2TurnItem::AssistantMessage(message) => {
                Some(("Assistant", &message.text))
            }
            _ => None,
        });
    let sections: Vec<_> = sections.collect();
    let mut selected: Vec<String> = Vec::new();
    let mut remaining = MAX_CHARS - utf16_len(HEADER) - 2;
    for (label, body) in sections.into_iter().rev() {
        if remaining == 0 {
            break;
        }
        let full = format!("{label}:\n{body}");
        let length = utf16_len(&full);
        if length <= remaining {
            selected.push(full);
            remaining = remaining.saturating_sub(length + 2);
            continue;
        }
        let prefix = format!("{label}:\n... ");
        let Some(room) = remaining
            .checked_sub(utf16_len(&prefix))
            .filter(|room| *room > 0)
        else {
            break;
        };
        let mut tail = super::super::text::utf16_suffix(body, room);
        // Start at a word, when one begins inside the tail.
        let cut_word = tail.len() < body.len()
            && !body[..body.len() - tail.len()].ends_with(char::is_whitespace)
            && !tail.starts_with(char::is_whitespace);
        if cut_word && let Some(space) = tail.find(char::is_whitespace) {
            tail = &tail[space..];
        }
        let tail = tail.trim_start();
        if !tail.is_empty() {
            selected.push(format!("{prefix}{tail}"));
        }
        break;
    }
    selected.reverse();
    selected.insert(0, HEADER.to_owned());
    selected.join("\n\n")
}

fn escaped_json(pairs: &[(&str, &str)]) -> String {
    let object: serde_json::Map<String, serde_json::Value> = pairs
        .iter()
        .map(|(key, value)| ((*key).to_owned(), serde_json::Value::from(*value)))
        .collect();
    serde_json::Value::Object(object)
        .to_string()
        .replace('&', "\\u0026")
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
}

/// The references a text makes to other context, as `kind:id`.
fn referenced_contexts(text: &str) -> BTreeSet<String> {
    const PREFIX: &str = "](vanish-context://v1/";
    let mut found = BTreeSet::new();
    let mut rest = text;
    while let Some(start) = rest.find(PREFIX) {
        rest = &rest[start + PREFIX.len()..];
        let Some(end) = rest.find(|c: char| c == ')' || c.is_whitespace()) else {
            break;
        };
        if rest[end..].starts_with(')')
            && let Some((kind, id)) = rest[..end].split_once('/')
        {
            found.insert(format!("{kind}:{id}"));
        }
    }
    found
}

/// Where the provider can read the replies and threads a message refers to.
fn with_context_sources(item: &OrchestrationV2TurnItem) -> Cow<'_, OrchestrationV2TurnItem> {
    let OrchestrationV2TurnItem::UserMessage(message) = item else {
        return Cow::Borrowed(item);
    };
    let Some(context) = &message.context else {
        return Cow::Borrowed(item);
    };
    let referenced = referenced_contexts(&message.text);
    if referenced.is_empty() {
        return Cow::Borrowed(item);
    }
    let mut emitted = BTreeSet::new();
    let mut text = message.text.clone();
    for record in &context.records {
        let (key, line) = match record {
            ComposerContextRecord::Response(response) => {
                let source = escaped_json(&[
                    ("threadId", response.citation.thread_id.as_str()),
                    ("environmentId", response.citation.environment_id.as_str()),
                    ("itemId", response.item_id.as_str()),
                ]);
                (
                    format!("response:{}", response.context_id.as_str()),
                    format!(
                        "\n[Reply {}: vanish_thread_read({source})]",
                        response.context_id.as_str()
                    ),
                )
            }
            ComposerContextRecord::Thread(thread) => {
                let source = escaped_json(&[
                    ("threadId", thread.thread_id.as_str()),
                    ("environmentId", thread.environment_id.as_str()),
                ]);
                (
                    format!("thread:{}", thread.context_id.as_str()),
                    format!(
                        "\n[Thread {}: vanish_thread_read({source})]",
                        thread.context_id.as_str()
                    ),
                )
            }
            _ => continue,
        };
        if referenced.contains(&key) && emitted.insert(key) {
            text.push_str(&line);
        }
    }
    if text == message.text {
        return Cow::Borrowed(item);
    }
    let mut message = message.clone();
    message.text = text;
    Cow::Owned(OrchestrationV2TurnItem::UserMessage(message))
}
