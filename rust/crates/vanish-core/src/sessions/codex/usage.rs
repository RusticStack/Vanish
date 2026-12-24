//! Token usage of a native thread's turns (`CodexTurnTokenUsage.ts`). Codex reports the
//! thread's running total and the last response's share; a turn's usage is what was added.

use std::collections::HashMap;

use serde::Deserialize;
use vanish_contracts::{DateTimeUtc, OrchestrationV2ProviderTurnTokenUsage, TurnTokenUsage};

#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Breakdown {
    total_tokens: i64,
    input_tokens: i64,
    cached_input_tokens: i64,
    cache_write_input_tokens: Option<i64>,
    output_tokens: i64,
    reasoning_output_tokens: i64,
}

/// `tokenUsage` of `thread/tokenUsage/updated`.
#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct ThreadTokenUsage {
    total: Breakdown,
    last: Breakdown,
    model_context_window: Option<i64>,
}

#[derive(Debug, Default)]
struct Accumulator {
    input: i64,
    cached_input: i64,
    cache_creation: Option<i64>,
    output: i64,
    reasoning: i64,
    observed: bool,
    has_subagents: bool,
}

impl Accumulator {
    fn new() -> Self {
        Self {
            cache_creation: Some(0),
            ..Self::default()
        }
    }
}

#[derive(Debug, Default)]
pub(super) struct UsageState {
    baseline: Option<Breakdown>,
    active_turn: Option<String>,
    turns: HashMap<String, Accumulator>,
}

fn regressed(previous: &Breakdown, current: &Breakdown) -> bool {
    current.input_tokens < previous.input_tokens
        || current.cached_input_tokens < previous.cached_input_tokens
        || current.output_tokens < previous.output_tokens
        || current.reasoning_output_tokens < previous.reasoning_output_tokens
}

impl UsageState {
    /// A new turn of the thread: only it collects from here on.
    pub(super) fn begin(&mut self, turn_id: &str) {
        if self.active_turn.as_deref() != Some(turn_id) {
            self.turns.clear();
            self.active_turn = Some(turn_id.to_owned());
            self.turns.insert(turn_id.to_owned(), Accumulator::new());
        }
    }

    pub(super) fn mark_subagents(&mut self, turn_id: &str) {
        self.turns
            .entry(turn_id.to_owned())
            .or_insert_with(Accumulator::new)
            .has_subagents = true;
    }

    pub(super) fn add(&mut self, turn_id: &str, usage: &ThreadTokenUsage) {
        let current = usage.total;
        if self.active_turn.as_deref() != Some(turn_id) {
            // A resumed thread seeds its baseline from a finished turn. Once the current turn
            // has usage, a lower total from another turn is stale, not a reset.
            let stale = self
                .active_turn
                .as_ref()
                .and_then(|active| self.turns.get(active))
                .is_some_and(|turn| turn.observed)
                && self
                    .baseline
                    .is_some_and(|baseline| regressed(&baseline, &current));
            if !stale {
                self.baseline = Some(current);
            }
            return;
        }
        let delta = match self.baseline {
            Some(previous) if !regressed(&previous, &current) => Breakdown {
                total_tokens: 0,
                input_tokens: current.input_tokens - previous.input_tokens,
                cached_input_tokens: current.cached_input_tokens - previous.cached_input_tokens,
                cache_write_input_tokens: match (
                    current.cache_write_input_tokens,
                    previous.cache_write_input_tokens,
                ) {
                    (Some(now), Some(before)) if now >= before => Some(now - before),
                    _ => None,
                },
                output_tokens: current.output_tokens - previous.output_tokens,
                reasoning_output_tokens: current.reasoning_output_tokens
                    - previous.reasoning_output_tokens,
            },
            _ => usage.last,
        };
        self.baseline = Some(current);
        let turn = self
            .turns
            .entry(turn_id.to_owned())
            .or_insert_with(Accumulator::new);
        if delta.input_tokens > 0
            || delta.cached_input_tokens > 0
            || delta.output_tokens > 0
            || delta.reasoning_output_tokens > 0
        {
            turn.observed = true;
        }
        turn.input += delta.input_tokens;
        turn.cached_input += delta.cached_input_tokens;
        turn.output += delta.output_tokens;
        turn.reasoning += delta.reasoning_output_tokens;
        turn.cache_creation = turn
            .cache_creation
            .zip(delta.cache_write_input_tokens)
            .map(|(sum, more)| sum + more);
    }

    /// The turn's usage as it ends. `model` is the thread model Codex last reported.
    pub(super) fn complete(
        &mut self,
        turn_id: &str,
        completed: bool,
        model: Option<&str>,
    ) -> TurnTokenUsage {
        let turn = self.turns.remove(turn_id);
        if self.active_turn.as_deref() == Some(turn_id) {
            self.active_turn = None;
        }
        let has_subagents = turn.as_ref().is_some_and(|turn| turn.has_subagents);
        let value = match turn.filter(|turn| turn.observed) {
            None => serde_json::json!({
                "usageStatus": "unavailable",
                "usageScope": "main_agent",
                "hasSubagents": has_subagents,
            }),
            // Codex counts cache reads and writes inside the input tokens.
            Some(turn) => {
                let mut value = serde_json::json!({
                    "usageStatus": if completed { "complete" } else { "partial" },
                    "usageScope": "main_agent",
                    "inputTokens": turn.input,
                    "cachedInputTokens": turn.input.min(turn.cached_input),
                    "outputTokens": turn.output,
                    "reasoningTokens": turn.output.min(turn.reasoning),
                    "hasSubagents": turn.has_subagents,
                });
                if let Some(cache) = turn.cache_creation {
                    value["cacheCreationTokens"] = turn.input.min(cache).into();
                }
                value
            }
        };
        let mut value = value;
        if let Some(model) = model {
            value["models"] = serde_json::json!([model]);
        }
        serde_json::from_value(value).unwrap_or_else(|_| unavailable())
    }
}

#[allow(
    clippy::expect_used,
    reason = "a constant of the contract; a test reads it"
)]
fn unavailable() -> TurnTokenUsage {
    serde_json::from_value(serde_json::json!({
        "usageStatus": "unavailable",
        "usageScope": "main_agent",
        "hasSubagents": false,
    }))
    .expect("constant usage")
}

/// The context usage a running turn shows.
pub(super) fn context_usage(
    usage: &ThreadTokenUsage,
    updated_at: DateTimeUtc,
) -> Option<OrchestrationV2ProviderTurnTokenUsage> {
    serde_json::from_value(serde_json::json!({
        "usedTokens": usage.last.total_tokens.max(0),
        "maxTokens": usage.model_context_window,
        "inputTokens": usage.last.input_tokens.max(0),
        "cachedInputTokens": usage.last.cached_input_tokens.max(0),
        "outputTokens": usage.last.output_tokens.max(0),
        "reasoningOutputTokens": usage.last.reasoning_output_tokens.max(0),
        "updatedAt": updated_at,
    }))
    .ok()
}
