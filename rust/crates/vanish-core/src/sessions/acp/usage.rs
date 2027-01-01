//! Token counts of a turn and the state of the native session.

use serde_json::{Value, json};
use vanish_contracts::{
    OrchestrationV2ProviderThreadNativeMetadata, ThreadTokenUsageSnapshot, TurnTokenUsage,
};

use super::records::read;

/// What the prompts of a turn used. A steered turn has several.
#[derive(Debug, Default)]
pub(super) struct TurnUsage {
    counted: bool,
    incomplete: bool,
    input: u64,
    output: u64,
    cache_read: Option<u64>,
    cache_write: Option<u64>,
    thought: Option<u64>,
    prompts: u64,
}

fn add(total: &mut Option<u64>, more: &Value) {
    if let Some(more) = more.as_u64() {
        *total = Some(total.unwrap_or(0) + more);
    }
}

impl TurnUsage {
    /// Adds the `usage` of a prompt's response.
    pub(super) fn add(&mut self, usage: &Value, grok: bool) {
        if !usage.is_object() {
            return;
        }
        self.counted = true;
        self.prompts += 1;
        let mut input = usage["inputTokens"].as_u64().unwrap_or(0);
        let cached = &usage["cachedReadTokens"];
        if grok {
            // Grok already counts cache hits in the prompt total.
            input = input.saturating_sub(cached.as_u64().unwrap_or(0));
            self.incomplete |= usage["usageIsIncomplete"] == true;
            add(&mut self.cache_write, &usage["cacheCreationTokens"]);
            add(&mut self.thought, &usage["reasoningTokens"]);
        } else {
            add(&mut self.cache_write, &usage["cachedWriteTokens"]);
            add(&mut self.thought, &usage["thoughtTokens"]);
        }
        self.input += input;
        self.output += usage["outputTokens"].as_u64().unwrap_or(0);
        add(&mut self.cache_read, cached);
    }

    /// The turn's count after `sent` prompts. Gemini counts input without what came from the
    /// cache; the contract counts it with.
    pub(super) fn total(
        &self,
        completed: bool,
        sent: u64,
        has_subagents: bool,
    ) -> Option<TurnTokenUsage> {
        if !self.counted {
            return read(json!({
                "usageScope": "main_agent",
                "usageStatus": "unavailable",
                "hasSubagents": has_subagents,
            }));
        }
        let input = self.input + self.cache_read.unwrap_or(0);
        let complete = completed && !self.incomplete && self.prompts >= sent;
        let mut total = json!({
            "usageScope": "main_agent",
            "usageStatus": if complete { "complete" } else { "partial" },
            "hasSubagents": has_subagents,
            "inputTokens": input,
            "outputTokens": self.output,
        });
        let cached = self.cache_read.map(|tokens| tokens.min(input));
        let parts = [
            ("cachedInputTokens", cached),
            (
                "cacheCreationTokens",
                self.cache_write
                    .map(|tokens| tokens.min(input - cached.unwrap_or(0))),
            ),
            (
                "reasoningTokens",
                self.thought.map(|tokens| tokens.min(self.output)),
            ),
        ];
        for (name, tokens) in parts {
            if let Some(tokens) = tokens {
                total[name] = tokens.into();
            }
        }
        read(total)
    }
}

/// The fill of the context window, from a `usage_update`.
pub(super) fn context_usage(update: &Value) -> Option<ThreadTokenUsageSnapshot> {
    let mut usage = json!({ "usedTokens": update["used"].as_u64()? });
    if let Some(size) = update["size"].as_u64().filter(|size| *size > 0) {
        usage["maxTokens"] = size.into();
    }
    let cost = &update["cost"];
    if let Some(currency) = cost["currency"].as_str().map(str::trim)
        && !currency.is_empty()
        && cost["amount"].is_number()
    {
        let currency: String = currency.chars().take(32).collect();
        usage["cost"] = json!({ "amount": cost["amount"], "currency": currency });
    }
    read(usage)
}

/// Takes the title and time of a `session_info_update` over. `null` removes one.
pub(super) fn merge_metadata(
    metadata: &mut Option<OrchestrationV2ProviderThreadNativeMetadata>,
    update: &Value,
) {
    let mut merged = metadata
        .as_ref()
        .and_then(|metadata| serde_json::to_value(metadata).ok())
        .unwrap_or_else(|| json!({}));
    for (name, limit) in [("title", 1_024), ("updatedAt", 128)] {
        match update.get(name) {
            Some(Value::Null) => merged[name] = Value::Null,
            Some(Value::String(text)) if !text.trim().is_empty() => {
                merged[name] = text.trim().chars().take(limit).collect::<String>().into();
            }
            _ => {}
        }
    }
    if let Some(merged) = read(merged) {
        *metadata = Some(merged);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grok_cache_reads_are_already_included_and_incomplete_totals_stay_partial() {
        let mut usage = TurnUsage::default();
        usage.add(
            &json!({"inputTokens": 100,"outputTokens": 9, "cachedReadTokens": 80,
            "cacheCreationTokens":10,"reasoningTokens":4,"usageIsIncomplete":true}),
            true,
        );
        let total = json!(usage.total(true, 1, true));
        assert_eq!(total["inputTokens"], 100);
        assert_eq!(total["cachedInputTokens"], 80);
        assert_eq!(total["reasoningTokens"], 4);
        assert_eq!(total["cacheCreationTokens"], 10);
        assert_eq!(total["hasSubagents"], true);
        assert_eq!(total["usageStatus"], "partial");
    }

    #[test]
    fn steered_turns_add_up_and_cached_input_counts() {
        let mut usage = TurnUsage::default();
        usage.add(&json!({"inputTokens": 10, "outputTokens": 4, "cachedReadTokens": 90, "thoughtTokens": 9}), false);
        usage.add(&json!({"inputTokens": 5, "outputTokens": 1}), false);
        let total = serde_json::to_value(usage.total(true, 2, false)).unwrap();
        assert_eq!(total["inputTokens"], 105);
        assert_eq!(total["cachedInputTokens"], 90);
        assert_eq!(total["reasoningTokens"], 5);
        assert_eq!(total["usageStatus"], "complete");
        let partial = serde_json::to_value(usage.total(true, 3, false)).unwrap();
        assert_eq!(partial["usageStatus"], "partial");
    }
}
