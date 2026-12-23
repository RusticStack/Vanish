//! Claude Code transcripts: one record per assistant line, plus one per advisor call.

use serde::Deserialize;
use serde_json::Value;

use crate::reader::Line;
use crate::records::{self, Record, Speed, Strings, Totals};
use crate::time;

// Claude Code uses this model for local placeholders that never reached the API.
const SYNTHETIC_MODEL: &str = "<synthetic>";

pub(crate) const MARKERS: &[&str] = &["\"usage\""];

/// Only what a record needs, so long message content is skipped and not kept.
#[derive(Deserialize)]
struct Entry {
    #[serde(rename = "type")]
    kind: Option<Value>,
    timestamp: Option<Value>,
    #[serde(rename = "requestId")]
    request_id: Option<Value>,
    #[serde(rename = "sessionId")]
    session_id: Option<Value>,
    #[serde(rename = "costUSD")]
    cost: Option<Value>,
    message: Option<Message>,
}

#[derive(Deserialize)]
struct Message {
    id: Option<Value>,
    model: Option<Value>,
    usage: Option<Value>,
}

/// A finite positive number, truncated; anything else is 0.
pub(crate) fn token_count(value: Option<&Value>) -> u32 {
    match value.and_then(Value::as_f64) {
        Some(count) if count > 0.0 => count.trunc() as u32,
        _ => 0,
    }
}

fn totals(usage: &Value) -> Totals {
    let output = token_count(usage.get("output_tokens"));
    let thinking = token_count(
        usage
            .get("output_tokens_details")
            .and_then(|details| details.get("thinking_tokens")),
    );
    Totals {
        uncached: token_count(usage.get("input_tokens")),
        cached: token_count(usage.get("cache_read_input_tokens")),
        cache_creation: token_count(usage.get("cache_creation_input_tokens")),
        output,
        reasoning: output.min(thinking),
    }
}

fn cache_creation_1h(usage: &Value) -> u32 {
    token_count(
        usage
            .get("cache_creation")
            .and_then(|split| split.get("ephemeral_1h_input_tokens")),
    )
}

pub(crate) fn parse(line: Line<'_>, strings: &mut Strings, out: &mut Vec<Record>) {
    let Some(entry) = line.decode::<Entry>() else {
        return;
    };
    let text = |value: &Option<Value>| value.as_ref().and_then(Value::as_str).map(str::to_owned);
    if entry.kind.as_ref().and_then(Value::as_str) != Some("assistant") {
        return;
    }
    let Some(message) = entry.message else {
        return;
    };
    let Some(usage) = message.usage.filter(|usage| usage.is_object()) else {
        return;
    };
    let Some(at_ms) = text(&entry.timestamp).and_then(|at| time::parse_ms(&at)) else {
        return;
    };
    let model = text(&message.model).unwrap_or_default();
    if model.is_empty() || model == SYNTHETIC_MODEL {
        return;
    }
    let message_id = text(&message.id);
    let request_id = text(&entry.request_id);
    let identity = (message_id.is_some() || request_id.is_some()).then(|| {
        format!(
            "{}:{}",
            message_id.unwrap_or_default(),
            request_id.unwrap_or_default()
        )
    });
    let session = records::intern(strings, &text(&entry.session_id).unwrap_or_default());
    let speed = if usage.get("speed").and_then(Value::as_str) == Some("fast") {
        Speed::Fast
    } else {
        Speed::Standard
    };
    out.push(Record {
        at_ms,
        totals: totals(&usage),
        cache_creation_1h: cache_creation_1h(&usage),
        cost: entry.cost.as_ref().and_then(Value::as_f64),
        key: identity
            .as_deref()
            .map_or(0, |identity| records::key(&["claude", identity])),
        model: records::intern(strings, &model),
        session,
        turn: 0,
        speed,
    });

    // The top-level usage is the main model's alone; advisor calls run on another model.
    let iterations = usage.get("iterations").and_then(Value::as_array);
    for (index, advisor) in iterations.into_iter().flatten().enumerate() {
        if advisor.get("type").and_then(Value::as_str) != Some("advisor_message") {
            continue;
        }
        let model = advisor.get("model").and_then(Value::as_str).unwrap_or("");
        if model.is_empty() || model == SYNTHETIC_MODEL {
            continue;
        }
        out.push(Record {
            at_ms,
            totals: totals(advisor),
            cache_creation_1h: cache_creation_1h(advisor),
            cost: None,
            key: identity.as_deref().map_or(0, |identity| {
                records::key(&["claude", &format!("{identity}:advisor:{index}")])
            }),
            model: records::intern(strings, model),
            session,
            turn: 0,
            speed,
        });
    }
}
