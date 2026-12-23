//! Reading GitHub's JSON without a type per query shape.

use serde_json::Value;

/// A string field, untrimmed.
pub fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

pub fn owned(value: &Value, key: &str) -> String {
    text(value, key).to_owned()
}

/// A string field, trimmed; blank is absent.
pub fn trimmed(value: &Value, key: &str) -> Option<String> {
    Some(text(value, key).trim())
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

pub fn flag(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or_default()
}

pub fn count(value: &Value, key: &str) -> u64 {
    value.get(key).and_then(Value::as_u64).unwrap_or_default()
}

/// A non-null object field.
pub fn object<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    value.get(key).filter(|value| !value.is_null())
}

/// An array field without its nulls.
pub fn list<'a>(value: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    value
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|item| !item.is_null())
}

/// The nodes of a connection field.
pub fn nodes<'a>(value: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    value
        .get(key)
        .into_iter()
        .flat_map(|connection| list(connection, "nodes"))
}

/// The cursor of the next page of a connection.
pub fn next_cursor(connection: &Value) -> Option<String> {
    let info = connection.get("pageInfo")?;
    flag(info, "hasNextPage")
        .then(|| trimmed(info, "endCursor"))
        .flatten()
}
