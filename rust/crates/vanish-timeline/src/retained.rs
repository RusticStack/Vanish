//! Which replies a folded turn keeps visible besides its last one
//! (`shared/turnFoldReplies`).

use std::collections::HashSet;

use crate::re::Matches as _;
use crate::text::utf16_len;

#[derive(Debug, Clone, Copy)]
pub(crate) enum Reply<'a> {
    Assistant {
        id: &'a str,
        text: &'a str,
        /// The provider's phase: `commentary` or `final_answer`.
        phase: Option<Phase>,
        /// Sent mid-turn as a notification.
        is_async: bool,
    },
    Steer,
    /// A settled subagent wake run folded into this turn starts here.
    Wake,
    QuestionAnswer,
    InteractivePause,
    Reasoning,
    Work {
        tool_name: Option<&'a str>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    Commentary,
    FinalAnswer,
}

const MAX_HOUSEKEEPING_TOOLS: usize = 4;
const MAX_WORK_AFTER_LONG_ANSWER: usize = 1;
const MIN_ANSWER_LENGTH: usize = 180;
const LONG_ANSWER: usize = 400;

re!(RICH_STRUCTURE, r"(?m)(?:^#{1,6}\s+\S|^```|^\|.+\|\s*$)");
re!(LIST_ITEM, r"(?m)^\s*(?:[-*+]|[0-9]+\.)\s+\S");
re!(
    QUESTION_TOOL,
    r"(?i)(?:^|[\s._:/-])(?:askuserquestion|ask_question)$"
);
re!(
    PAUSE_TOOL,
    r"(?i)(?:^|[\s._:/-])(?:askuserquestion|ask_question|request_secret)$"
);
re!(
    HOUSEKEEPING_TOOL,
    r"(?i)(?:^|[._:/-])(?:watch_pull_request|unwatch_pull_request|link_pull_requests?|link_issue|vanish_background_wait|taskstop|manage_task|vanish_preview_close|preview_close|device_close|vanish_thread_organize)$"
);
re!(
    INTERIM,
    r"(?i)^(?:now )?(?:let me|i(?:['’]ll| will| am|['’]m) (?:now |going to )?(?:check|read|look|inspect|run|search|edit|update|fix|test|verify|start|open|create|write|build|investigate|fetch|pull|push|commit|wait|watch|review|compare|trace|find|grep|scan|query|continue|proceed|try|clean|kill|stop)|i(?:['’]m| am) (?:now |still |currently )?(?:checking|reading|looking|inspecting|running|searching|editing|updating|fixing|testing|verifying|starting|opening|creating|writing|building|investigating|fetching|pulling|pushing|committing|waiting|watching|reviewing|comparing|tracing|finding|grepping|scanning|querying|continuing|proceeding|trying|cleaning|killing|stopping))(?-u:\b)"
);
re!(
    ANSWER_OPENER,
    r"(?i)^(?:now )?let me\s+(?:just |briefly )?(?:take a (?:moment|second) to )?(?:know|be (?:clear|honest|direct|upfront|explicit)|summari[sz]e|explain|clarify|recap|answer|restate|reiterate)(?-u:\b)"
);

/// First-person progress notes such as "Let me check" or "I'm running". English only.
#[must_use]
pub fn is_interim(text: &str) -> bool {
    let text = text.trim();
    INTERIM.hits(text) && !ANSWER_OPENER.hits(text)
}

fn is_short_interim(text: &str) -> bool {
    utf16_len(text) < 320
        && !text.contains("\n\n")
        && !RICH_STRUCTURE.hits(text)
        && !LIST_ITEM.hits(text)
        && is_interim(text)
}

/// A short sign-off with no headings, code, tables or real list.
fn is_thin(text: &str) -> bool {
    utf16_len(text) <= 260
        && !RICH_STRUCTURE.hits(text)
        && LIST_ITEM
            .as_ref()
            .is_none_or(|r| r.find_iter(text).nth(1).is_none())
}

/// A reply long enough to be an answer rather than narration between tool calls.
#[must_use]
pub fn is_substantive(text: &str) -> bool {
    let text = text.trim();
    utf16_len(text) >= 120 && !is_short_interim(text)
}

fn is_async(entry: &Reply<'_>) -> bool {
    matches!(entry, Reply::Assistant { is_async: true, .. })
}

fn tool_is(entry: &Reply<'_>, pattern: &crate::re::Pattern) -> bool {
    matches!(entry, Reply::Work { tool_name: Some(name) } if pattern.hits(name))
}

/// The reply reached by walking back from `index` past reasoning and whatever
/// `skip` accepts.
fn reply_before<'r, 'a>(
    entries: &'r [Reply<'a>],
    index: usize,
    mut skip: impl FnMut(&Reply<'a>) -> bool,
) -> Option<&'r Reply<'a>> {
    entries[..index]
        .iter()
        .rev()
        .find(|entry| !matches!(entry, Reply::Reasoning) && !skip(entry))
        .filter(|entry| matches!(entry, Reply::Assistant { .. }))
}

pub(crate) fn retained_replies<'a>(entries: &[Reply<'a>], retained: &mut HashSet<&'a str>) {
    for (index, entry) in entries.iter().enumerate() {
        match *entry {
            Reply::Assistant {
                id, is_async: true, ..
            } => {
                retained.insert(id);
            }
            Reply::QuestionAnswer => {
                let reply = reply_before(entries, index, |skipped| {
                    is_async(skipped) || tool_is(skipped, &QUESTION_TOOL)
                });
                if let Some(&Reply::Assistant { id, phase, .. }) = reply
                    && phase != Some(Phase::Commentary)
                {
                    retained.insert(id);
                }
            }
            Reply::Steer => {
                let mut crossed_pause = false;
                let reply = reply_before(entries, index, |skipped| {
                    if is_async(skipped) {
                        return true;
                    }
                    let pause = matches!(skipped, Reply::InteractivePause | Reply::QuestionAnswer)
                        || tool_is(skipped, &PAUSE_TOOL);
                    crossed_pause |= pause;
                    pause
                });
                if let Some(&Reply::Assistant {
                    id, text, phase, ..
                }) = reply
                    && phase != Some(Phase::Commentary)
                    && (crossed_pause || is_substantive(text))
                {
                    retained.insert(id);
                }
            }
            Reply::Wake => {
                if let Some(&Reply::Assistant {
                    id, text, phase, ..
                }) = reply_before(entries, index, is_async)
                    && phase != Some(Phase::Commentary)
                    && is_substantive(text)
                {
                    retained.insert(id);
                }
            }
            _ => {}
        }
    }

    let Some(terminal) = entries.iter().rposition(|entry| {
        matches!(
            entry,
            Reply::Assistant {
                is_async: false,
                ..
            }
        )
    }) else {
        return;
    };
    let Reply::Assistant { text: last, .. } = entries[terminal] else {
        return;
    };
    let last = last.trim();
    if !is_thin(last) {
        return;
    }
    let mut housekeeping = 0;
    let mut work = 0;
    let reply = reply_before(entries, terminal, |skipped| match skipped {
        Reply::Wake => true,
        Reply::Assistant { text, is_async, .. } => {
            *is_async || utf16_len(text.trim()) < MIN_ANSWER_LENGTH
        }
        _ if tool_is(skipped, &HOUSEKEEPING_TOOL) => {
            housekeeping += 1;
            housekeeping <= MAX_HOUSEKEEPING_TOOLS
        }
        Reply::Work { .. } => {
            work += 1;
            work <= MAX_WORK_AFTER_LONG_ANSWER
        }
        _ => false,
    });
    let Some(&Reply::Assistant {
        id,
        text,
        phase: None,
        ..
    }) = reply
    else {
        return;
    };
    let text = text.trim();
    let length = utf16_len(text);
    if work > 0 && length < LONG_ANSWER {
        return;
    }
    if length * 2 >= utf16_len(last) * 3 && !is_short_interim(text) {
        retained.insert(id);
    }
}
