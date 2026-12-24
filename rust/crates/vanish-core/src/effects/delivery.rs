//! Handing the history of other sessions to the native session that takes a turn
//! (`ContextHandoffDelivery.ts`, `handoffBudget.ts`).

use std::borrow::Cow;
use std::collections::HashSet;

use vanish_contracts::{
    ModelSelection, OrchestrationV2ContextHandoff, OrchestrationV2ContextHandoffDelivery,
    OrchestrationV2HistoricalMessage, OrchestrationV2ProviderThread, OrchestrationV2ProviderTurn,
    OrchestrationV2Run, OrchestrationV2RunAttempt, ThreadTokenUsageSnapshot, TurnItemId,
};

use crate::decide::handoff::history::{
    self, SelectInput, history_cost, render_history, select_history,
};
use crate::model::Error;

use super::checkpoint::record;

/// A wire value of an enum without data.
pub(super) fn wire<S: serde::Serialize>(value: &S) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn command_start(text: &str) -> bool {
    let mut chars = text.trim_start().chars();
    if chars.next() != Some('/') {
        return false;
    }
    let rest = chars.as_str();
    let name = rest.find(|c: char| c.is_whitespace() || c == '/');
    match name {
        Some(0) => false,
        Some(end) => !rest[end..].starts_with('/'),
        None => !rest.is_empty(),
    }
}

/// Whether a user message's text starts with a slash command.
pub(super) fn is_slash_command(text: &str) -> bool {
    command_start(text)
}

/// Keeps quoted history from running as commands: a word joiner after each command's slash.
pub(super) fn quote_slash_commands(text: &str) -> Cow<'_, str> {
    let is_command = |index: usize| {
        let before = text[..index].chars().next_back();
        if before.is_some_and(|c| !c.is_whitespace()) {
            return false;
        }
        let rest = &text[index + 1..];
        let end = rest.find(|c: char| c.is_whitespace() || c == '/');
        match end {
            Some(0) => false,
            Some(end) => !rest[end..].starts_with('/'),
            None => !rest.is_empty(),
        }
    };
    let slashes: Vec<usize> = text
        .match_indices('/')
        .map(|(index, _)| index)
        .filter(|index| is_command(*index))
        .collect();
    if slashes.is_empty() {
        return Cow::Borrowed(text);
    }
    let mut quoted = String::with_capacity(text.len() + slashes.len() * 3);
    let mut from = 0;
    for index in slashes {
        quoted.push_str(&text[from..=index]);
        quoted.push('\u{2060}');
        from = index + 1;
    }
    quoted.push_str(&text[from..]);
    Cow::Owned(quoted)
}

/// Stored history is mostly prose and tool output, about four UTF-8 bytes per token.
pub(super) fn estimate_text_tokens(text: &str) -> u64 {
    (text.len() as u64).div_ceil(4)
}

/// The usage to budget from: native occupancy survives a selection change, the previous model's
/// window and compaction threshold do not.
pub(super) fn usage_for_handoff(
    same_native_thread: bool,
    same_selection: bool,
    previous: Option<ThreadTokenUsageSnapshot>,
) -> Result<Option<ThreadTokenUsageSnapshot>, Error> {
    let Some(previous) = previous.filter(|_| same_native_thread) else {
        return Ok(None);
    };
    if same_selection {
        return Ok(Some(previous));
    }
    let mut kept = serde_json::Map::new();
    kept.insert("usedTokens".to_owned(), previous.used_tokens.into());
    if let Some(max) = previous.max_tokens.filter(|max| *max > 0) {
        kept.insert("maxTokens".to_owned(), max.into());
    }
    record(serde_json::Value::Object(kept)).map(Some)
}

/// The usage and selection of the latest accepted turn of the native session.
pub(super) fn latest_native_usage<'a>(
    provider_thread: &OrchestrationV2ProviderThread,
    runs: &'a [OrchestrationV2Run],
    attempts: &[OrchestrationV2RunAttempt],
    turns: &[OrchestrationV2ProviderTurn],
) -> Result<Option<(ThreadTokenUsageSnapshot, &'a ModelSelection)>, Error> {
    let Some(native) = provider_thread
        .native_thread_ref
        .as_ref()
        .and_then(|reference| reference.native_id.as_ref())
    else {
        return Ok(None);
    };
    let mut latest: Option<(&OrchestrationV2ProviderTurn, &OrchestrationV2Run)> = None;
    for turn in turns {
        if turn.provider_thread_id != provider_thread.id || turn.token_usage.is_none() {
            continue;
        }
        let Some(attempt) = turn
            .run_attempt_id
            .as_ref()
            .and_then(|id| attempts.iter().find(|attempt| &attempt.id == id))
        else {
            continue;
        };
        if attempt.native_thread_id.as_ref() != Some(native)
            || attempt.provider_thread_id != provider_thread.id
            || attempt.root_node_id != turn.node_id
        {
            continue;
        }
        let Some(run) = runs.iter().find(|run| run.id == attempt.run_id) else {
            continue;
        };
        let reported = |turn: &OrchestrationV2ProviderTurn| {
            turn.token_usage
                .as_ref()
                .map(|usage| usage.updated_at.clone())
        };
        if wire(&run.status) == "rolled_back"
            || latest.is_some_and(|(found, _)| reported(found) >= reported(turn))
        {
            continue;
        }
        latest = Some((turn, run));
    }
    let Some((turn, run)) = latest else {
        return Ok(None);
    };
    let Some(usage) = &turn.token_usage else {
        return Ok(None);
    };
    let mut kept = serde_json::Map::new();
    kept.insert("usedTokens".to_owned(), usage.used_tokens.into());
    if let Some(max) = usage.max_tokens.flatten().filter(|max| *max > 0) {
        kept.insert("maxTokens".to_owned(), max.into());
    }
    let usage = record(serde_json::Value::Object(kept))?;
    Ok(Some((usage, &run.model_selection)))
}

/// Ids of the items a handoff says it left out.
pub(super) fn omitted_ids(handoff: &OrchestrationV2ContextHandoff) -> Vec<TurnItemId> {
    let history = handoff
        .history
        .as_ref()
        .and_then(|history| history.omitted_item_ids.as_ref());
    let delivery = handoff
        .delivery
        .as_ref()
        .and_then(|delivery| delivery.omitted_item_ids.as_ref());
    history
        .into_iter()
        .chain(delivery)
        .flatten()
        .cloned()
        .collect()
}

pub(super) fn native_thread_id(provider_thread: &OrchestrationV2ProviderThread) -> Option<String> {
    provider_thread
        .native_thread_ref
        .as_ref()
        .and_then(|reference| reference.native_id.clone())
}

/// The handoff still has to reach the native session.
fn is_pending(handoff: &OrchestrationV2ContextHandoff, native: Option<&str>) -> bool {
    native.is_none()
        || handoff.delivery.as_ref().is_none_or(|delivery| {
            Some(delivery.native_thread_id.as_str()) != native
                || wire(&delivery.status) == "pending"
        })
}

/// What a delivery would send, worked out before anything is written.
pub(super) struct Prepared {
    pub pending: Vec<OrchestrationV2ContextHandoff>,
    messages: Vec<OrchestrationV2HistoricalMessage>,
    context: String,
    omitted: HashSet<TurnItemId>,
    native: Option<String>,
}

pub(super) enum Delivery {
    /// Nothing to send now.
    None,
    Send(Box<Prepared>),
}

/// Why a delivery cannot happen.
pub(super) enum Refused {
    /// The history does not fit in the thread's window.
    Budget,
}

pub(super) const UNCERTAIN_DELIVERY: &str =
    "Historical context delivery is uncertain; replace the native thread before retrying.";
pub(super) const BUDGET_EXCEEDED: &str = "The request leaves too little context for a provider handoff. Shorten the request or use \
     a larger-context model; the current request has not been truncated.";
pub(super) const BACKGROUND_WORK: &str = "The target provider still has background work running. Wait for it to finish or stop it \
     before retrying the handoff.";

fn summary_line(handoff: &OrchestrationV2ContextHandoff) -> String {
    let strategy = wire(&handoff.strategy);
    let strategy = if strategy == "fork_delta_summary" {
        "merge_back / fork_delta_summary".to_owned()
    } else {
        strategy
    };
    let coverage = handoff.history.as_ref().map_or_else(
        || {
            format!(
                "From thread {}, runs {}-{}. Recover history with vanish_thread_read, view=activity, \
                 afterPosition=-1; paginate with afterPosition=nextPosition, and use \
                 itemId/textOffset for long items.",
                handoff.thread_id,
                handoff.covered_run_ordinals.from,
                handoff.covered_run_ordinals.to
            )
        },
        |history| history.coverage.clone(),
    );
    format!("Context handoff ({strategy}):\n{coverage}")
}

/// `deliverContextHandoffs` up to the writes: which handoffs go, and what text they make.
pub(super) fn prepare(
    handoffs: &[OrchestrationV2ContextHandoff],
    provider_thread: &OrchestrationV2ProviderThread,
    budget: u64,
    defer_inline: bool,
    injects: bool,
    delivered: &HashSet<TurnItemId>,
) -> Result<Delivery, Refused> {
    let native = native_thread_id(provider_thread);
    let pending: Vec<OrchestrationV2ContextHandoff> = handoffs
        .iter()
        .filter(|handoff| is_pending(handoff, native.as_deref()))
        .cloned()
        .collect();
    if pending.is_empty() || (defer_inline && !injects) {
        return Ok(Delivery::None);
    }
    let mut coverage = pending
        .iter()
        .map(summary_line)
        .collect::<Vec<_>>()
        .join("\n");
    if history_cost(&[], &coverage) > 4_000.min(budget / 2) {
        let mut strategies: Vec<String> = Vec::new();
        for handoff in &pending {
            let strategy = wire(&handoff.strategy);
            if !strategies.contains(&strategy) {
                strategies.push(strategy);
            }
        }
        let thread = provider_thread
            .app_thread_id
            .as_ref()
            .unwrap_or(&pending[0].thread_id);
        coverage = format!(
            "Context handoff ({}). {} handoff records; detailed coverage references omitted. \
             Recover an omitted item only when the request needs it, with \
             vanish_thread_read({{threadId:\"{thread}\",view:\"activity\",itemId:\"<omitted item ID>\",\
             maxCharsPerItem:4000}}); continue long text with textOffset=nextTextOffset until \
             null. Follow fork/handoff source references in activity. Items included below need \
             no read.",
            strategies.join(", "),
            pending.len()
        );
    }
    let mut seen = delivered.clone();
    let mut messages = Vec::new();
    for message in pending
        .iter()
        .filter_map(|handoff| handoff.history.as_ref())
        .flat_map(|history| &history.messages)
    {
        if !seen.insert(message.item_id.clone()) {
            continue;
        }
        let mut message = message.clone();
        // Quoting breaks the command match, so classify first. A record stored without the flag
        // may have lost its attachments, so it keeps its place as an instruction.
        if wire(&message.role) == "user" && message.text.trim().eq_ignore_ascii_case("/compact") {
            message.compaction_command = Some(message.compaction_command == Some(true));
        }
        message.text = quote_slash_commands(&message.text).into_owned();
        messages.push(message);
    }
    let old = pending
        .iter()
        .filter(|handoff| handoff.history.is_none())
        .map(|handoff| handoff.summary_text.as_str())
        .collect::<Vec<_>>()
        .join("\n\n");
    let old = quote_slash_commands(&old);
    let with_old = format!("{coverage}\n{old}");
    let full = if !old.is_empty() && history_cost(&[], &with_old) + 512 <= budget {
        with_old
    } else {
        coverage
    };
    let omitted_items = pending
        .iter()
        .filter_map(|handoff| handoff.history.as_ref())
        .map(|history| history.omitted_items)
        .sum();
    let omitted_item_ids: Vec<TurnItemId> = pending
        .iter()
        .filter_map(|handoff| handoff.history.as_ref())
        .filter_map(|history| history.omitted_item_ids.as_ref())
        .flatten()
        .cloned()
        .collect();
    let selected = select_history(SelectInput {
        messages,
        coverage: &full,
        omitted_items,
        omitted_item_ids: &omitted_item_ids,
        budget,
    });
    if history_cost(&selected.messages, &selected.context) > budget {
        return if defer_inline {
            Ok(Delivery::None)
        } else {
            Err(Refused::Budget)
        };
    }
    Ok(Delivery::Send(Box::new(Prepared {
        pending,
        omitted: selected.omitted_item_ids.iter().cloned().collect(),
        messages: selected.messages,
        context: selected.context,
        native,
    })))
}

impl Prepared {
    /// The text to inject or to put ahead of the prompt.
    pub(super) fn text(&self) -> String {
        render_history(&self.messages, &self.context)
    }

    pub(super) fn native(&self) -> Option<&str> {
        self.native.as_deref()
    }

    /// The session already holds an injection whose outcome is unknown.
    pub(super) fn uncertain(&self) -> bool {
        self.pending.iter().any(|handoff| {
            handoff.delivery.as_ref().is_some_and(|delivery| {
                Some(delivery.native_thread_id.as_str()) == self.native()
                    && wire(&delivery.status) == "pending"
            })
        })
    }

    /// The handoffs with their delivery state. Without a native session there is none to record.
    pub(super) fn marked(
        &self,
        status: &str,
        run_id: &str,
    ) -> Result<Vec<OrchestrationV2ContextHandoff>, Error> {
        self.pending
            .iter()
            .map(|handoff| {
                let mut marked = handoff.clone();
                if let Some(native) = self.native() {
                    let ids = |wanted_omitted: bool| -> Vec<&TurnItemId> {
                        let Some(history) = &handoff.history else {
                            return Vec::new();
                        };
                        if wanted_omitted {
                            history
                                .messages
                                .iter()
                                .map(|message| &message.item_id)
                                .filter(|id| self.omitted.contains(*id))
                                .collect()
                        } else {
                            self.messages
                                .iter()
                                .map(|message| &message.item_id)
                                .filter(|id| {
                                    history
                                        .messages
                                        .iter()
                                        .any(|candidate| &candidate.item_id == *id)
                                })
                                .collect()
                        }
                    };
                    let delivery: OrchestrationV2ContextHandoffDelivery =
                        record(serde_json::json!({
                            "nativeThreadId": native,
                            "status": status,
                            "runId": run_id,
                            "omittedItemIds": ids(true),
                            "itemIds": ids(false),
                        }))?;
                    marked.delivery = Some(delivery);
                }
                Ok(marked)
            })
            .collect()
    }
}

/// The token cap of one handoff (`VANISH_CONTEXT_HANDOFF_TOKEN_CAP`).
pub(super) fn token_cap() -> u64 {
    std::env::var("VANISH_CONTEXT_HANDOFF_TOKEN_CAP")
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .unwrap_or(history::DEFAULT_HANDOFF_TOKEN_CAP)
        .max(1_024)
}

#[cfg(test)]
mod tests {
    use super::{is_slash_command, quote_slash_commands};

    #[test]
    fn slash_commands_are_the_ones_the_original_matches() {
        for command in ["/compact", "  /goal ship it", "/a\n"] {
            assert!(is_slash_command(command), "{command:?}");
        }
        for plain in ["/usr/bin", "a /compact", "/ x", "/"] {
            assert!(!is_slash_command(plain), "{plain:?}");
        }
        assert_eq!(
            quote_slash_commands("run /compact in /usr/bin"),
            "run /\u{2060}compact in /usr/bin"
        );
    }
}
