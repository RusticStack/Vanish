//! Subagent rows: which are live, how they are counted and named, and which
//! wake notifications belong to the turn that launched them
//! (`state/subagentRuntime`).

use std::collections::{HashMap, HashSet};

use vanish_contracts::{
    OrchestrationV2NotificationSource as Source, OrchestrationV2TurnItem as TurnItem,
};

use crate::folds::Key;
use crate::item::is_active;
use crate::text::{utf16_len, utf16_prefix, wire};

/// The item type as the wire names it.
pub(crate) const fn type_name(item: &TurnItem) -> &'static str {
    match item {
        TurnItem::Notification(_) => "notification",
        TurnItem::UserMessage(_) => "user_message",
        TurnItem::AssistantMessage(_) => "assistant_message",
        TurnItem::Reasoning(_) => "reasoning",
        TurnItem::ProposedPlan(_) => "proposed_plan",
        TurnItem::TodoList(_) => "todo_list",
        TurnItem::UserInputRequest(_) => "user_input_request",
        TurnItem::FileChange(_) => "file_change",
        TurnItem::CommandExecution(_) => "command_execution",
        TurnItem::FileSearch(_) => "file_search",
        TurnItem::WebSearch(_) => "web_search",
        TurnItem::ApprovalRequest(_) => "approval_request",
        TurnItem::Checkpoint(_) => "checkpoint",
        TurnItem::RunInterruptRequest(_) => "run_interrupt_request",
        TurnItem::RunInterruptResult(_) => "run_interrupt_result",
        TurnItem::SystemNotice(_) => "system_notice",
        TurnItem::Error(_) => "error",
        TurnItem::Compaction(_) => "compaction",
        TurnItem::Handoff(_) => "handoff",
        TurnItem::Fork(_) => "fork",
        TurnItem::ThreadCreated(_) => "thread_created",
        TurnItem::SecretRequest(_) => "secret_request",
        TurnItem::LinkRequest(_) => "link_request",
        TurnItem::HandoffRequest(_) => "handoff_request",
        TurnItem::Subagent(_) => "subagent",
        TurnItem::DynamicTool(_) => "dynamic_tool",
    }
}

pub(crate) fn is_live(item: &TurnItem) -> bool {
    matches!(item, TurnItem::Subagent(v) if is_active(v.status))
}

/// Follow-ups queued to one linked-environment thread are separate items but
/// one subagent.
pub(crate) fn count_live<'a>(items: impl IntoIterator<Item = &'a TurnItem>) -> usize {
    let mut remote = HashSet::new();
    items
        .into_iter()
        .filter(|item| match item {
            TurnItem::Subagent(v) if is_active(v.status) => {
                v.remote_child.as_ref().is_none_or(|child| {
                    remote.insert((child.environment_id.as_str(), child.thread_id.as_str()))
                })
            }
            _ => false,
        })
        .count()
}

/// A prompt as a title of at most 80 UTF-16 units.
pub(crate) fn prompt_title(prompt: &str) -> String {
    if utf16_len(prompt) <= 80 {
        return prompt.to_owned();
    }
    format!("{}...", utf16_prefix(prompt, 77))
}

/// A child can finish after another prompt; a wake joins only the turn known to
/// have launched it.
#[derive(Default)]
pub(crate) struct WakeMatcher<'a> {
    tasks: HashMap<&'a str, Key<'a>>,
    threads: HashMap<&'a str, Key<'a>>,
}

impl<'a> WakeMatcher<'a> {
    pub(crate) fn record(&mut self, item: &'a TurnItem, run: Key<'a>) {
        let TurnItem::Subagent(v) = item else {
            return;
        };
        self.tasks.insert(v.subagent_id.as_str(), run);
        if let Some(thread) = &v.child_thread_id {
            self.threads.insert(thread.as_str(), run);
        }
    }

    pub(crate) fn matches(&self, item: &TurnItem, run: Key<'_>) -> bool {
        let TurnItem::Notification(v) = item else {
            return false;
        };
        if matches!(wire(&v.outcome).as_str(), "updated" | "unknown") {
            return false;
        }
        match &v.source {
            Source::DelegatedTask(source) => {
                !source.task_ids.is_empty()
                    && source
                        .task_ids
                        .iter()
                        .all(|id| self.tasks.get(id.as_str()) == Some(&run))
            }
            Source::Subagent(source) => {
                v.source_run_id
                    .as_ref()
                    .map(|id| Key::Run(id.as_str()))
                    .or_else(|| {
                        source
                            .child_thread_id
                            .as_ref()
                            .and_then(|thread| self.threads.get(thread.as_str()).copied())
                    })
                    == Some(run)
            }
            _ => false,
        }
    }
}
