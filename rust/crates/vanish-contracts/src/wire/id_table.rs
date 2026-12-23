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
