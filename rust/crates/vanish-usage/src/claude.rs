//! Claude Code transcripts: one record per assistant line, plus one per advisor call.

use std::borrow::Cow;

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

#[derive(Deserialize)]
struct FastEntry<'a> {
    #[serde(rename = "type", borrow)]
    kind: Option<Cow<'a, str>>,
    #[serde(borrow)]
    timestamp: Option<Cow<'a, str>>,
    #[serde(rename = "requestId", borrow)]
    request_id: Option<Cow<'a, str>>,
    #[serde(rename = "sessionId", borrow)]
    session_id: Option<Cow<'a, str>>,
    #[serde(rename = "costUSD")]
    cost: Option<f64>,
    #[serde(borrow)]
    message: Option<FastMessage<'a>>,
}

#[derive(Deserialize)]
struct FastMessage<'a> {
    #[serde(borrow)]
    id: Option<Cow<'a, str>>,
    #[serde(borrow)]
    model: Option<Cow<'a, str>>,
    #[serde(borrow)]
    usage: Option<FastUsage<'a>>,
}

#[derive(Deserialize)]
struct FastCacheCreation {
    ephemeral_1h_input_tokens: Option<f64>,
}

#[derive(Deserialize)]
struct FastOutputDetails {
    thinking_tokens: Option<f64>,
}

#[derive(Deserialize)]
struct FastIteration<'a> {
    #[serde(rename = "type", borrow)]
    kind: Option<Cow<'a, str>>,
    #[serde(borrow)]
    model: Option<Cow<'a, str>>,
    input_tokens: Option<f64>,
    cache_read_input_tokens: Option<f64>,
    cache_creation_input_tokens: Option<f64>,
    output_tokens: Option<f64>,
    output_tokens_details: Option<FastOutputDetails>,
    cache_creation: Option<FastCacheCreation>,
}

#[derive(Deserialize)]
struct FastUsage<'a> {
    input_tokens: Option<f64>,
    cache_read_input_tokens: Option<f64>,
    cache_creation_input_tokens: Option<f64>,
    output_tokens: Option<f64>,
    output_tokens_details: Option<FastOutputDetails>,
    cache_creation: Option<FastCacheCreation>,
    #[serde(borrow)]
    speed: Option<Cow<'a, str>>,
    #[serde(borrow)]
    iterations: Option<Vec<FastIteration<'a>>>,
}

fn fast_count(value: Option<f64>) -> u32 {
    match value {
        Some(count) if count > 0.0 => count.trunc() as u32,
        _ => 0,
    }
}

fn push_fast(entry: FastEntry<'_>, strings: &mut Strings, out: &mut Vec<Record>) {
    if entry.kind.as_deref() != Some("assistant") {
        return;
    }
    let Some(message) = entry.message else {
        return;
    };
    let Some(usage) = message.usage else {
        return;
    };
    let Some(at_ms) = entry.timestamp.as_deref().and_then(time::parse_ms) else {
        return;
    };
    let model = message.model.as_deref().unwrap_or("");
    if model.is_empty() || model == SYNTHETIC_MODEL {
        return;
    }
    let message_id = message.id.as_deref();
    let request_id = entry.request_id.as_deref();
    let identity = (message_id.is_some() || request_id.is_some())
        .then(|| format!("{}:{}", message_id.unwrap_or(""), request_id.unwrap_or("")));
    let session = records::intern(strings, entry.session_id.as_deref().unwrap_or(""));
    let speed = if usage.speed.as_deref() == Some("fast") {
        Speed::Fast
    } else {
        Speed::Standard
    };
    let output = fast_count(usage.output_tokens);
    let thinking = fast_count(
        usage
            .output_tokens_details
            .as_ref()
            .and_then(|d| d.thinking_tokens),
    );
    out.push(Record {
        at_ms,
        totals: Totals {
            uncached: fast_count(usage.input_tokens),
            cached: fast_count(usage.cache_read_input_tokens),
            cache_creation: fast_count(usage.cache_creation_input_tokens),
            output,
            reasoning: output.min(thinking),
        },
        cache_creation_1h: fast_count(
            usage
                .cache_creation
                .as_ref()
                .and_then(|c| c.ephemeral_1h_input_tokens),
        ),
        cost: entry.cost,
        key: identity
            .as_deref()
            .map_or(0, |identity| records::key(&["claude", identity])),
        model: records::intern(strings, model),
        session,
        turn: 0,
        speed,
    });
    for (index, advisor) in usage.iterations.into_iter().flatten().enumerate() {
        if advisor.kind.as_deref() != Some("advisor_message") {
            continue;
        }
        let model = advisor.model.as_deref().unwrap_or("");
        if model.is_empty() || model == SYNTHETIC_MODEL {
            continue;
        }
        let output = fast_count(advisor.output_tokens);
        let thinking = fast_count(
            advisor
                .output_tokens_details
                .as_ref()
                .and_then(|d| d.thinking_tokens),
        );
        out.push(Record {
            at_ms,
            totals: Totals {
                uncached: fast_count(advisor.input_tokens),
                cached: fast_count(advisor.cache_read_input_tokens),
                cache_creation: fast_count(advisor.cache_creation_input_tokens),
                output,
                reasoning: output.min(thinking),
            },
            cache_creation_1h: fast_count(
                advisor
                    .cache_creation
                    .as_ref()
                    .and_then(|c| c.ephemeral_1h_input_tokens),
            ),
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

pub(crate) fn parse(line: Line<'_>, strings: &mut Strings, out: &mut Vec<Record>) {
    if let Line::Whole(bytes) = &line
        && let Ok(entry) = serde_json::from_slice::<FastEntry<'_>>(bytes)
    {
        push_fast(entry, strings, out);
        return;
    }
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
