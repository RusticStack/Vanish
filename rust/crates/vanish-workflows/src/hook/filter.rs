//! A task's webhook filters: all of them must match before anything runs.

use serde_json::Value;
use vanish_contracts as wire;
use wire::ScheduledTaskWebhookFilter as Filter;
use wire::ScheduledTaskWebhookFilterEqualsOp as Op;

use super::Request;
use super::template::{Resolver, has_wildcard};

fn scalar(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn path(filter: &Filter) -> &str {
    match filter {
        Filter::Equals(f) => &f.path,
        Filter::In(f) => &f.path,
        Filter::Exists(f) => &f.path,
    }
}

fn text_matches(filter: &Filter, text: &str) -> bool {
    match filter {
        Filter::Equals(f) => match f.op {
            Op::Equals => text == f.value,
            Op::NotEquals => text != f.value,
            Op::StartsWith => text.starts_with(&f.value),
        },
        Filter::In(f) => f.value.iter().any(|v| v == text),
        Filter::Exists(_) => true,
    }
}

fn matches(filter: &Filter, value: Option<&Value>) -> bool {
    let exists = matches!(filter, Filter::Exists(_));
    if let Some(Value::Array(all)) = value
        && has_wildcard(path(filter))
    {
        if exists {
            return all.iter().any(|v| !v.is_null());
        }
        let mut texts = all.iter().filter_map(scalar);
        // "Not equals" holds for a list only if no element is the value.
        return match filter {
            Filter::Equals(f) if f.op == Op::NotEquals => texts.all(|t| t != f.value),
            _ => texts.any(|t| text_matches(filter, &t)),
        };
    }
    if exists {
        return value.is_some_and(|v| !v.is_null());
    }
    value
        .and_then(scalar)
        .is_some_and(|text| text_matches(filter, &text))
}

/// Why the request is turned down, naming the first filter that did not match.
pub fn failed(filters: &[Filter], request: &Request) -> Option<String> {
    let resolver = Resolver::new(request);
    filters.iter().enumerate().find_map(|(index, filter)| {
        let value = resolver.resolve(path(filter));
        (!matches(filter, value.as_ref()))
            .then(|| format!("Filter {} ({}) did not match.", index + 1, path(filter)))
    })
}
