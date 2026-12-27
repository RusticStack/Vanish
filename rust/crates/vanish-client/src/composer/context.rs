//! How much of the model's context the conversation fills, and when it is worth summarizing.

use std::collections::HashSet;

use vanish_contracts::{
    DateTimeUtc, IdleCompactionMode, OrchestrationV2ContextPart,
    OrchestrationV2ProviderTurnTokenUsage as TurnUsage, OrchestrationV2RunStatus as RunStatus,
    OrchestrationV2RuntimeRequestStatus as RequestStatus,
    OrchestrationV2TurnItemStatus as ItemStatus, ServerProvider,
};

use super::models::{Selection, continues, provider};
use super::queue;
use super::turn::{active_run, session};
use crate::ServerConfig;
use crate::chat::{ChatData, ProviderThread, TurnItem};

/// Below this nothing is won by summarizing first.
const MIN_TOKENS: u64 = 200_000;
/// How long Claude remembers what it was sent, with some slack.
const CACHE_MILLIS: i64 = 70 * 60_000;
/// What the user picked in Claude Code's own question to not be offered this again.
const NEVER_ASK: &str = "Don't ask again";
const RESUME_QUESTION: (&str, &str) = ("This session is ", "Compact it before continuing?");

/// Tokens the conversation takes of what the model can hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContextUse {
    pub used: u64,
    pub max: Option<u64>,
    /// What the last turn sent, how much of that the provider still knew, and what came back.
    pub input: Option<u64>,
    pub cached: Option<u64>,
    pub output: Option<u64>,
}

struct Measured {
    usage: ContextUse,
    /// Epoch milliseconds.
    at: i64,
    /// How long the provider remembers it, where it says so.
    cache_millis: Option<i64>,
}

fn millis(text: &str) -> i64 {
    DateTimeUtc::parse(text).map_or(0, |at| at.epoch_millis())
}

fn active_thread(data: &ChatData) -> Option<&ProviderThread> {
    let id = data.thread.active_provider_thread_id.as_ref()?;
    data.provider_threads.get(id.as_str()).map(AsRef::as_ref)
}

/// The newest report of the current conversation. Turns that were taken back do not count.
fn latest_report<'a>(data: &'a ChatData, thread: Option<&ProviderThread>) -> Option<&'a TurnUsage> {
    let undone: HashSet<&str> = data
        .attempts
        .values()
        .filter(|attempt| {
            data.runs
                .get(attempt.run_id.as_str())
                .is_some_and(|run| run.status == RunStatus::RolledBack)
        })
        .map(|attempt| attempt.id.as_str())
        .collect();
    data.provider_turns
        .values()
        .filter(|turn| thread.is_none_or(|thread| turn.provider_thread_id == thread.id))
        .filter(|turn| {
            turn.run_attempt_id
                .as_ref()
                .is_none_or(|attempt| !undone.contains(attempt.as_str()))
        })
        .filter_map(|turn| turn.token_usage.as_ref())
        // Of equal times the later one, as `max_by_key` does.
        .max_by_key(|usage| millis(&usage.updated_at))
}

fn measure(data: &ChatData) -> Option<Measured> {
    let thread = active_thread(data);
    let report = latest_report(data, thread);
    let reported = thread.and_then(|thread| Some((thread.context_usage.as_ref()?, thread)));
    let max = report
        .and_then(|report| report.max_tokens.flatten())
        .or_else(|| reported.and_then(|(usage, _)| usage.max_tokens));
    let current = report
        .map(|report| Measured {
            usage: ContextUse {
                used: report.used_tokens,
                max: report.max_tokens.flatten(),
                input: report.input_tokens,
                cached: report.cached_input_tokens,
                output: report.output_tokens,
            },
            at: millis(&report.updated_at),
            cache_millis: report
                .prompt_cache_ttl_ms
                .and_then(|ttl| i64::try_from(ttl).ok()),
        })
        .or_else(|| {
            reported.map(|(usage, thread)| Measured {
                usage: ContextUse {
                    used: usage.used_tokens,
                    max: usage.max_tokens,
                    input: usage.input_tokens,
                    cached: usage.cached_input_tokens,
                    output: usage.output_tokens,
                },
                at: thread.updated_at.epoch_millis(),
                cache_millis: None,
            })
        });
    let compacted = data
        .turn_items
        .values()
        .rev()
        .find_map(|item| match &**item {
            TurnItem::Compaction(item)
                if item.status == ItemStatus::Completed
                    && (thread.is_none()
                        || item.provider_thread_id.is_none()
                        || item.provider_thread_id.as_ref() == thread.map(|thread| &thread.id)) =>
            {
                Some(&**item)
            }
            _ => None,
        });
    let Some(compacted) = compacted else {
        return current;
    };
    let at = compacted
        .completed_at
        .unwrap_or(compacted.updated_at)
        .epoch_millis();
    // A report from before the summary measures what the summary replaced.
    if current.as_ref().is_some_and(|current| current.at >= at) {
        return current;
    }
    compacted.after_token_count.map(|used| Measured {
        usage: ContextUse {
            used,
            max,
            input: None,
            cached: None,
            output: None,
        },
        at,
        cache_millis: current.and_then(|current| current.cache_millis),
    })
}

/// How full the model's context is.
#[must_use]
pub fn context_use(data: &ChatData) -> Option<ContextUse> {
    let mut found = measure(data)?.usage;
    // Claude Code summarizes long before the model's own limit when it is set to.
    let filled = active_thread(data)
        .and_then(|thread| thread.native_metadata.as_ref())
        .and_then(|metadata| metadata.claude_context_window.as_ref())
        .map(|window| window.tokens);
    found.max = match (found.max, filled) {
        (Some(max), Some(filled)) => Some(max.min(filled)),
        (max, filled) => max.or(filled),
    };
    Some(found)
}

/// Something that fills the context, such as the agent's tools. The largest come first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextPart {
    pub name: String,
    pub tokens: u64,
    /// What it is made of, where that is known.
    pub items: Vec<(String, u64)>,
}

/// Whether the agent of a chat can say what fills its context, while it runs.
#[must_use]
pub fn tells_context_parts(data: &ChatData) -> bool {
    session(data).is_some_and(|session| session.capabilities.context.reports_parts == Some(true))
}

/// So many items of a part are named; the rest is one line.
const NAMED: usize = 5;

/// A file by its folder and name, which tell the project's from the user's own.
fn short(name: &str) -> &str {
    let mut cuts = name.rmatch_indices(['/', '\\']);
    cuts.nth(1).map_or(name, |(at, _)| &name[at + 1..])
}

pub(super) fn shown_part(part: OrchestrationV2ContextPart) -> ContextPart {
    let mut items: Vec<(String, u64)> = part
        .items
        .into_iter()
        .map(|item| (short(&item.name).to_owned(), item.tokens))
        .collect();
    if items.len() > NAMED + 1 {
        let rest = items.split_off(NAMED);
        let tokens = rest.iter().map(|(_, tokens)| tokens).sum();
        items.push((format!("{} more", rest.len()), tokens));
    }
    ContextPart {
        name: part.name,
        tokens: part.tokens,
        items,
    }
}

/// What to do with long conversations that rest, as the settings of the server say.
fn compaction_mode(config: &ServerConfig, provider: &ServerProvider) -> IdleCompactionMode {
    let own = config
        .settings
        .provider_instances
        .get(&provider.instance_id)
        .and_then(|instance| instance.config.as_ref())
        .and_then(|config| config.get("idleCompaction"))
        .and_then(|mode| mode.as_str())
        .and_then(|mode| mode.parse().ok());
    own.or(config.settings.idle_compaction)
        .unwrap_or(IdleCompactionMode::OnReturn)
}

/// Whether the user told Claude Code not to offer this again in this chat.
fn declined_for_good(data: &ChatData) -> bool {
    data.runtime_requests.values().any(|request| {
        request.status == RequestStatus::Resolved
            && request.answers.as_ref().is_some_and(|answers| {
                answers.iter().any(|(question, answer)| {
                    answer.as_str() == Some(NEVER_ASK)
                        && question.starts_with(RESUME_QUESTION.0)
                        && question.ends_with(RESUME_QUESTION.1)
                })
            })
    })
}

/// The tokens the next message would send again although the provider forgot them, or when that
/// will be so. Then it is worth summarizing the conversation first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CompactionOffer {
    pub tokens: Option<u64>,
    /// Epoch milliseconds from which it is offered, when nothing else changes.
    pub from: Option<i64>,
}

/// Whether to offer a summary before the next message at `now`.
#[must_use]
pub fn compaction_offer(
    data: &ChatData,
    config: &ServerConfig,
    selection: &Selection,
    now: i64,
) -> CompactionOffer {
    let nothing = CompactionOffer::default();
    let Some(provider) = provider(config, &selection.instance) else {
        return nothing;
    };
    let possible = provider.driver.as_str() == "claudeAgent"
        && active_run(data).is_none()
        && compaction_mode(config, provider) != IdleCompactionMode::Off
        && provider
            .slash_commands
            .iter()
            .any(|command| command.name == "compact")
        && continues(data, config, &selection.instance)
        && !queue::held(data)
        && !data
            .runtime_requests
            .values()
            .any(|request| request.status == RequestStatus::Pending)
        && data
            .runs
            .values()
            .any(|run| run.status != RunStatus::RolledBack && run.started_at.is_some())
        && !declined_for_good(data);
    let measured = possible.then(|| measure(data)).flatten();
    let Some(measured) = measured.filter(|measured| measured.usage.used >= MIN_TOKENS) else {
        return nothing;
    };
    let from = measured
        .at
        .saturating_add(measured.cache_millis.unwrap_or(CACHE_MILLIS));
    if from <= now {
        CompactionOffer {
            tokens: Some(measured.usage.used),
            from: None,
        }
    } else {
        CompactionOffer {
            tokens: None,
            from: Some(from),
        }
    }
}
