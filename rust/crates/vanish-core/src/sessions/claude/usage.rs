//! Token counts: what fills the context window now (`claudeProviderTurnTokenUsage`), and what a
//! turn used (`normalizeClaudeTurnTokenUsage`), from the usage objects the program reports.

use std::collections::BTreeMap;
use std::time::Duration;

use serde_json::{Map, Value, json};
use vanish_contracts::{DateTimeUtc, OrchestrationV2ProviderTurnTokenUsage, TurnTokenUsage};

fn count(value: &Value) -> Option<u64> {
    let number = value.as_f64().filter(|n| n.is_finite() && *n >= 0.0)?;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a finite, non-negative token count"
    )]
    Some(number.round() as u64)
}

/// A `message_delta` counts for its message so far; what it leaves out stays as
/// `message_start` said.
pub(super) fn merge_usage(current: &mut Value, delta: &Value) {
    let (Some(current), Some(delta)) = (current.as_object_mut(), delta.as_object()) else {
        return;
    };
    for (key, value) in delta {
        if !value.is_null() {
            current.insert(key.clone(), value.clone());
        }
    }
}

/// The context window in use after a request. `None` for a request that reports no input.
pub(super) fn context_usage(
    usage: &Value,
    max_tokens: Option<u64>,
    requested_at: Option<DateTimeUtc>,
    now: DateTimeUtc,
) -> Option<OrchestrationV2ProviderTurnTokenUsage> {
    // After an advisor call the totals of the response count the same context twice.
    let sample = usage["iterations"]
        .as_array()
        .and_then(|list| list.iter().rfind(|i| i["type"] == "message"))
        .unwrap_or(usage);
    let field = |name: &str| count(&sample[name]).unwrap_or(0);
    let cached = field("cache_read_input_tokens");
    let input = field("input_tokens") + field("cache_creation_input_tokens") + cached;
    if input == 0 {
        return None;
    }
    let output = field("output_tokens");
    let created = &usage["cache_creation"];
    let ttl = if count(&created["ephemeral_1h_input_tokens"]).unwrap_or(0) > 0 {
        Some(Duration::from_secs(60 * 60))
    } else if count(&created["ephemeral_5m_input_tokens"]).unwrap_or(0) > 0 {
        Some(Duration::from_secs(5 * 60))
    } else {
        None
    };
    let mut snapshot = json!({
        "usedTokens": input + output,
        "maxTokens": max_tokens,
        "inputTokens": input,
        "cachedInputTokens": cached,
        "outputTokens": output,
        "reasoningOutputTokens": 0,
        "updatedAt": now,
    });
    if let Some(ttl) = ttl {
        snapshot["promptCacheTtlMs"] = json!(u64::try_from(ttl.as_millis()).unwrap_or(u64::MAX));
        // The cache lives from the start of the request, not from the end of its answer.
        let millis = i64::try_from(ttl.as_millis()).unwrap_or(i64::MAX);
        if let Some(expires) = requested_at
            .and_then(|at| DateTimeUtc::from_epoch_millis(at.epoch_millis() + millis).ok())
        {
            snapshot["promptCacheExpiresAt"] = json!(expires);
        }
    }
    serde_json::from_value(snapshot).ok()
}

/// The window after a compaction, of which only the size is known.
pub(super) fn compacted_usage(
    used_tokens: u64,
    max_tokens: Option<u64>,
    now: DateTimeUtc,
) -> Option<OrchestrationV2ProviderTurnTokenUsage> {
    serde_json::from_value(json!({
        "usedTokens": used_tokens, "maxTokens": max_tokens, "updatedAt": now,
    }))
    .ok()
}

/// Input and output per model in `modelUsage`, which grows for the life of one process.
pub(super) type Ledger = BTreeMap<String, (u64, u64)>;

pub(super) fn ledger(model_usage: &Value) -> Option<Ledger> {
    let models = model_usage.as_object().filter(|m| !m.is_empty())?;
    models
        .iter()
        .map(|(model, entry)| {
            let input = count(&entry["inputTokens"])?
                + count(&entry["cacheReadInputTokens"]).unwrap_or(0)
                + count(&entry["cacheCreationInputTokens"]).unwrap_or(0);
            Some((model.clone(), (input, count(&entry["outputTokens"])?)))
        })
        .collect()
}

/// Growth since `previous`; unknown without a baseline or when a count went backwards.
pub(super) fn ledger_growth(
    previous: Option<&Ledger>,
    current: Option<&Ledger>,
) -> Option<(u64, u64)> {
    let (previous, current) = (previous?, current?);
    if previous.iter().any(|(model, before)| {
        current
            .get(model)
            .is_none_or(|after| after.0 < before.0 || after.1 < before.1)
    }) {
        return None;
    }
    Some(current.iter().fold((0, 0), |total, (model, after)| {
        let before = previous.get(model).copied().unwrap_or_default();
        (total.0 + after.0 - before.0, total.1 + after.1 - before.1)
    }))
}

/// The window the program measures `api_model` against. It drops `[1m]` from a Claude model id.
pub(super) fn reported_window(model_usage: &Value, api_model: &str) -> Option<u64> {
    let window = |id: &str| count(&model_usage[id]["contextWindow"]).filter(|w| *w > 0);
    window(api_model).or_else(|| window(api_model.strip_suffix("[1m]")?))
}

const BILLED: [&str; 4] = [
    "input_tokens",
    "cache_read_input_tokens",
    "cache_creation_input_tokens",
    "output_tokens",
];

/// What a turn used. `results` are the `result` messages it consumed, the last one final: a steer
/// cuts a segment off, and each reports only its own usage.
pub(super) fn turn_usage(
    results: &[Value],
    ledger: Option<(u64, u64)>,
    has_subagents: bool,
    completed: bool,
    models: &[String],
) -> Option<TurnTokenUsage> {
    let last = results.last();
    let empty = Value::Null;
    let final_usage = last.map_or(&empty, |r| &r["usage"]);
    let mut total = final_usage.as_object().cloned().unwrap_or_else(Map::new);
    let earlier = &results[..results.len().saturating_sub(1)];
    if !earlier.is_empty() {
        let add = |last: Option<u64>, path: &[&str]| {
            earlier
                .iter()
                .filter_map(|r| {
                    let mut value = &r["usage"];
                    for key in path {
                        value = &value[*key];
                    }
                    count(value)
                })
                .fold(last, |sum, more| Some(sum.unwrap_or(0) + more))
        };
        for field in BILLED {
            if let Some(sum) = add(total.get(field).and_then(count), &[field]) {
                total.insert(field.to_owned(), sum.into());
            }
        }
        let thinking = add(
            count(&final_usage["output_tokens_details"]["thinking_tokens"]),
            &["output_tokens_details", "thinking_tokens"],
        );
        if let Some(thinking) = thinking {
            total.insert(
                "output_tokens_details".to_owned(),
                json!({ "thinking_tokens": thinking }),
            );
        }
    }
    let total = Value::Object(total);

    let uncached = count(&total["input_tokens"]);
    let cached = count(&total["cache_read_input_tokens"]);
    let creation = count(&total["cache_creation_input_tokens"]);
    let output = count(&total["output_tokens"]);
    let thinking = count(&total["output_tokens_details"]["thinking_tokens"]);
    // A field that is there but is no count makes the input unknown.
    let part = |name: &str, value: Option<u64>| {
        if total[name].is_null() {
            Some(0)
        } else {
            value
        }
    };
    let input = match (
        uncached,
        part("cache_read_input_tokens", cached),
        part("cache_creation_input_tokens", creation),
    ) {
        (Some(uncached), Some(cached), Some(creation)) => Some(uncached + cached + creation),
        _ => None,
    };

    let mut usage = json!({ "usageScope": "main_agent", "hasSubagents": has_subagents });
    if !models.is_empty() {
        usage["models"] = json!(models);
    }
    if last.is_some_and(|r| r["local_command"].as_str().is_some_and(|c| !c.is_empty())) {
        usage["localCommand"] = json!(true);
    }
    let success = last.is_some_and(|r| r["subtype"] == "success");
    let known = [uncached, cached, creation, output]
        .iter()
        .any(Option::is_some);
    let positive = [uncached, cached, creation, output]
        .iter()
        .any(|v| v.is_some_and(|v| v > 0));
    if !known || (!success && !positive) {
        usage["usageStatus"] = json!("unavailable");
        return serde_json::from_value(usage).ok();
    }
    // The result leaves out the subagent and compaction work that the ledger records.
    if let (Some((all_in, all_out)), Some(input), Some(output)) = (ledger, input, output)
        && all_in >= input
        && all_out >= output
    {
        usage["otherUsage"] =
            json!({ "inputTokens": all_in - input, "outputTokens": all_out - output });
    }
    if let Some(cached) = cached {
        usage["cachedInputTokens"] = json!(cached);
    }
    if let Some(creation) = creation {
        usage["cacheCreationTokens"] = json!(creation);
    }
    if let (Some(thinking), Some(output)) = (thinking, output) {
        usage["reasoningTokens"] = json!(thinking.min(output));
    }
    if let Some(input) = input {
        usage["inputTokens"] = json!(input);
    }
    if let Some(output) = output {
        usage["outputTokens"] = json!(output);
    }
    let whole = completed
        && success
        && count(&final_usage["input_tokens"]).is_some()
        && count(&final_usage["output_tokens"]).is_some()
        && input.is_some()
        && output.is_some()
        && BILLED
            .iter()
            .all(|f| final_usage[*f].is_null() || count(&final_usage[*f]).is_some());
    usage["usageStatus"] = json!(if whole { "complete" } else { "partial" });
    serde_json::from_value(usage).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steered_segments_are_added() {
        let segment = json!({ "subtype": "error_during_execution", "usage": {
            "input_tokens": 3, "output_tokens": 4, "cache_read_input_tokens": 10 } });
        let last = json!({ "subtype": "success", "usage": {
            "input_tokens": 1, "output_tokens": 2, "cache_creation_input_tokens": 5 } });
        let usage = turn_usage(&[segment, last], Some((30, 6)), false, true, &[]).unwrap();
        assert_eq!(
            serde_json::to_value(usage).unwrap(),
            json!({
                "usageScope": "main_agent", "hasSubagents": false, "usageStatus": "complete",
                "inputTokens": 19, "outputTokens": 6, "cachedInputTokens": 10,
                "cacheCreationTokens": 5, "otherUsage": { "inputTokens": 11, "outputTokens": 0 },
            })
        );
    }
}
