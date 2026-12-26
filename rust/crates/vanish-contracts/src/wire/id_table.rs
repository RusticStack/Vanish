//! Interns the values under `id`, `*Id` and `*Ids` of each record into `ids`.

use std::collections::HashMap;

use serde_json::{Map, Value};

/// Where the records of a value are.
#[derive(Clone, Copy)]
pub(super) enum Container {
    /// The top level of the value.
    Whole,
    Field(&'static str),
    /// This value has no records.
    Absent,
}

type Target = fn(&Map<String, Value>) -> Container;

fn is_id_key(key: &str) -> bool {
    key == "id" || key.ends_with("Id")
}

/// Calls `visit` on every id slot of one record.
fn record_ids(record: &mut Map<String, Value>, visit: &mut impl FnMut(&mut Value)) {
    for (key, value) in record.iter_mut() {
        if is_id_key(key) {
            visit(value);
        } else if key.ends_with("Ids") {
            if let Value::Array(items) = value {
                items.iter_mut().for_each(&mut *visit);
            }
        } else if key == "item"
            && let Value::Object(item) = value
        {
            record_ids(item, visit);
        }
    }
}

/// Visits the records of a container: each object member and each object of each array member.
fn container_ids(container: &mut Map<String, Value>, visit: &mut impl FnMut(&mut Value)) {
    for value in container.values_mut() {
        match value {
            Value::Array(records) => {
                for record in records {
                    if let Value::Object(record) = record {
                        record_ids(record, visit);
                    }
                }
            }
            Value::Object(record) => record_ids(record, visit),
            _ => {}
        }
    }
}

pub(super) fn expand(value: &mut Value, target: Target) {
    let Value::Object(object) = value else { return };
    if !object.get("ids").is_some_and(Value::is_array) {
        return;
    }
    let Some(Value::Array(ids)) = object.shift_remove("ids") else {
        return;
    };
    let records = match target(object) {
        Container::Whole => object,
        Container::Field(field) => match object.get_mut(field) {
            Some(Value::Object(records)) => records,
            _ => return,
        },
        Container::Absent => return,
    };
    container_ids(records, &mut |slot| {
        if let Some(position) = slot.as_u64() {
            *slot = usize::try_from(position)
                .ok()
                .and_then(|position| ids.get(position))
                .cloned()
                .unwrap_or(Value::Null);
        }
    });
}

fn intern(records: &mut Map<String, Value>, ids: &mut Vec<Value>) {
    // Keyed by JSON text, which keeps the number 1 apart from the string "1".
    let mut positions = HashMap::<String, usize>::new();
    container_ids(records, &mut |slot| {
        if slot.is_string() || slot.is_number() {
            let position = *positions.entry(slot.to_string()).or_insert_with(|| {
                ids.push(slot.clone());
                ids.len() - 1
            });
            *slot = position.into();
        }
    });
}

pub(super) fn compact(mut value: Value, target: Target) -> Value {
    let Value::Object(object) = &mut value else {
        return value;
    };
    if object.get("idTable") != Some(&Value::Bool(true)) {
        return value;
    }
    object.shift_remove("idTable");
    let mut ids = Vec::new();
    match target(object) {
        Container::Whole => intern(object, &mut ids),
        Container::Field(field) => match object.get_mut(field) {
            Some(Value::Object(records)) => intern(records, &mut ids),
            _ => return value,
        },
        Container::Absent => return value,
    }
    object.insert("ids".to_owned(), ids.into());
    value
}

fn push_resolved<'a>(out: &mut String, slot: &'a str, ids: &[&'a str]) {
    if let Some(pos) = crate::json::parse_canonical_u64(slot) {
        let resolved = usize::try_from(pos)
            .ok()
            .and_then(|pos| ids.get(pos).copied())
            .unwrap_or("null");
        out.push_str(resolved);
    } else {
        out.push_str(slot);
    }
}

fn expand_record_raw<'a>(out: &mut String, raw: &'a str, ids: &[&'a str]) -> Option<()> {
    out.push('{');
    let mut first = true;
    crate::json::for_each_field(raw, |key, val| {
        if !first {
            out.push(',');
        }
        first = false;
        out.push('"');
        out.push_str(key);
        out.push_str("\":");
        if is_id_key(key) {
            push_resolved(out, val, ids);
        } else if key.ends_with("Ids") && val.starts_with('[') {
            out.push('[');
            let mut first_item = true;
            crate::json::for_each_element(val, |item| {
                if !first_item {
                    out.push(',');
                }
                first_item = false;
                push_resolved(out, item, ids);
                Some(())
            })?;
            out.push(']');
        } else if key == "item" && val.starts_with('{') {
            expand_record_raw(out, val, ids)?;
        } else {
            out.push_str(val);
        }
        Some(())
    })?;
    out.push('}');
    Some(())
}

fn expand_container_raw<'a>(out: &mut String, raw: &'a str, ids: &[&'a str]) -> Option<()> {
    out.push('{');
    let mut first = true;
    crate::json::for_each_field(raw, |key, val| {
        if key == "ids" {
            return Some(());
        }
        if !first {
            out.push(',');
        }
        first = false;
        out.push('"');
        out.push_str(key);
        out.push_str("\":");
        if val.starts_with('[') {
            out.push('[');
            let mut first_item = true;
            crate::json::for_each_element(val, |item| {
                if !first_item {
                    out.push(',');
                }
                first_item = false;
                if item.starts_with('{') {
                    expand_record_raw(out, item, ids)?;
                } else {
                    out.push_str(item);
                }
                Some(())
            })?;
            out.push(']');
        } else if val.starts_with('{') {
            expand_record_raw(out, val, ids)?;
        } else {
            out.push_str(val);
        }
        Some(())
    })?;
    out.push('}');
    Some(())
}

pub(super) fn expand_raw(raw: &str, target_raw: fn(Option<&str>) -> Container) -> Option<String> {
    let ids_raw = crate::json::top_field_raw(raw, "ids")??;
    if !ids_raw.starts_with('[') {
        return None;
    }
    let mut ids = Vec::new();
    crate::json::for_each_element(ids_raw, |item| {
        ids.push(item);
        Some(())
    })?;
    let kind_raw = crate::json::top_field_raw(raw, "kind")?;
    let kind_str = kind_raw.and_then(|v| {
        v.strip_prefix('"')?
            .strip_suffix('"')
            .filter(|s| !s.contains('\\'))
    });
    if kind_raw.is_some() && kind_raw != Some("null") && kind_str.is_none() {
        return None;
    }
    let container = target_raw(kind_str);
    let mut out = String::with_capacity(raw.len() + raw.len() / 2);
    match container {
        Container::Whole => expand_container_raw(&mut out, raw, &ids)?,
        Container::Field(field) => {
            out.push('{');
            let mut first = true;
            crate::json::for_each_field(raw, |key, val| {
                if key == "ids" {
                    return Some(());
                }
                if !first {
                    out.push(',');
                }
                first = false;
                out.push('"');
                out.push_str(key);
                out.push_str("\":");
                if key == field && val.starts_with('{') {
                    expand_container_raw(&mut out, val, &ids)?;
                } else {
                    out.push_str(val);
                }
                Some(())
            })?;
            out.push('}');
        }
        Container::Absent => {
            out.push('{');
            let mut first = true;
            crate::json::for_each_field(raw, |key, val| {
                if key == "ids" {
                    return Some(());
                }
                if !first {
                    out.push(',');
                }
                first = false;
                out.push('"');
                out.push_str(key);
                out.push_str("\":");
                out.push_str(val);
                Some(())
            })?;
            out.push('}');
        }
    }
    Some(out)
}
