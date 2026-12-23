//! Reading GitHub's JSON, where any field may be missing or `null`.

use serde_json::Value;

pub fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

pub fn owned(value: &Value, key: &str) -> String {
    text(value, key).to_owned()
}

/// The text of `key`, unless it is blank.
pub fn trimmed(value: &Value, key: &str) -> Option<String> {
    Some(text(value, key).trim().to_owned()).filter(|text| !text.is_empty())
}

pub fn flag(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}

pub fn count(value: &Value, key: &str) -> u64 {
    value.get(key).and_then(Value::as_u64).unwrap_or(0)
}

pub fn list<'a>(value: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    value
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

/// The `nodes` of the connection `key`.
pub fn nodes<'a>(value: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    value
        .get(key)
        .into_iter()
        .flat_map(|connection| list(connection, "nodes"))
}
