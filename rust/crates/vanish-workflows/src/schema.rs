//! The part of JSON Schema that `input` and `returns` take.

use serde_json::{Map, Value};

const TYPES: [&str; 7] = [
    "object", "array", "string", "number", "integer", "boolean", "null",
];
const OTHER_KEYS: [&str; 14] = [
    "enum",
    "const",
    "required",
    "additionalProperties",
    "items",
    "minItems",
    "maxItems",
    "minLength",
    "maxLength",
    "minimum",
    "maximum",
    "anyOf",
    "title",
    "description",
];

/// Whether `schema` uses only what [`validate`] checks, so nothing is silently not checked.
pub fn check(schema: &Value) -> Result<(), String> {
    if schema.is_boolean() {
        return Ok(());
    }
    let Some(object) = schema.as_object() else {
        return Err("a schema is a map".to_owned());
    };
    for (key, value) in object {
        match key.as_str() {
            "type" => {
                let known = |v: &Value| v.as_str().is_some_and(|t| TYPES.contains(&t));
                if !(known(value) || value.as_array().is_some_and(|all| all.iter().all(known))) {
                    return Err(format!("`type` is one of {}", TYPES.join(", ")));
                }
            }
            "properties" => {
                let Some(properties) = value.as_object() else {
                    return Err("`properties` is a map of schemas".to_owned());
                };
                properties.values().try_for_each(check)?;
            }
            "items" | "additionalProperties" => check(value)?,
            "anyOf" => {
                let Some(all) = value.as_array() else {
                    return Err("`anyOf` is a list of schemas".to_owned());
                };
                all.iter().try_for_each(check)?;
            }
            key if OTHER_KEYS.contains(&key) => {}
            key => return Err(format!("`{key}` is not supported in a schema")),
        }
    }
    Ok(())
}

/// Turns down keys an object schema does not name, as an agent's result is held to.
pub fn close(schema: &mut Value) {
    let Some(object) = schema.as_object_mut() else {
        return;
    };
    if object.contains_key("properties") && !object.contains_key("additionalProperties") {
        object.insert("additionalProperties".to_owned(), Value::Bool(false));
    }
    for (key, value) in object.iter_mut() {
        match (key.as_str(), value) {
            ("properties", Value::Object(all)) => all.values_mut().for_each(close),
            ("items" | "additionalProperties", value) => close(value),
            ("anyOf", Value::Array(all)) => all.iter_mut().for_each(close),
            _ => {}
        }
    }
}

fn is(value: &Value, kind: &str) -> bool {
    match kind {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "number" => value.is_number(),
        "integer" => value.as_f64().is_some_and(|n| n.fract() == 0.0),
        "boolean" => value.is_boolean(),
        _ => value.is_null(),
    }
}

/// Why `value` does not fit, saying where in it.
pub fn validate(schema: &Value, value: &Value) -> Result<(), String> {
    at(schema, value, "value")
}

fn at(schema: &Value, value: &Value, path: &str) -> Result<(), String> {
    let object = match schema {
        Value::Bool(false) => return Err(format!("{path} is not allowed")),
        Value::Object(object) => object,
        _ => return Ok(()),
    };
    if let Some(kind) = object.get("type") {
        let fits = match kind {
            Value::Array(all) => all.iter().filter_map(Value::as_str).any(|k| is(value, k)),
            kind => kind.as_str().is_some_and(|k| is(value, k)),
        };
        if !fits {
            return Err(format!("{path} must be of type {kind}"));
        }
    }
    if let Some(all) = object.get("enum").and_then(Value::as_array)
        && !all.contains(value)
    {
        return Err(format!(
            "{path} must be one of {}",
            Value::Array(all.clone())
        ));
    }
    if let Some(expected) = object.get("const")
        && expected != value
    {
        return Err(format!("{path} must be {expected}"));
    }
    if let Some(all) = object.get("anyOf").and_then(Value::as_array)
        && !all.iter().any(|one| at(one, value, path).is_ok())
    {
        return Err(format!("{path} fits none of the allowed forms"));
    }
    let limit = |key: &str| object.get(key).and_then(Value::as_f64);
    let within = |n: f64, low: &str, high: &str, what: &str| {
        if limit(low).is_some_and(|low| n < low) || limit(high).is_some_and(|high| n > high) {
            Err(format!("{path} has a {what} out of range"))
        } else {
            Ok(())
        }
    };
    match value {
        Value::Number(n) => within(n.as_f64().unwrap_or(0.0), "minimum", "maximum", "value")?,
        Value::String(s) => within(s.chars().count() as f64, "minLength", "maxLength", "length")?,
        Value::Array(items) => {
            within(items.len() as f64, "minItems", "maxItems", "length")?;
            if let Some(schema) = object.get("items") {
                for (index, item) in items.iter().enumerate() {
                    at(schema, item, &format!("{path}[{index}]"))?;
                }
            }
        }
        Value::Object(fields) => object_fits(object, fields, path)?,
        _ => {}
    }
    Ok(())
}

fn object_fits(
    schema: &Map<String, Value>,
    fields: &Map<String, Value>,
    path: &str,
) -> Result<(), String> {
    for name in schema
        .get("required")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if !fields.contains_key(name) {
            return Err(format!("{path}.{name} is missing"));
        }
    }
    let properties = schema.get("properties").and_then(Value::as_object);
    for (name, field) in fields {
        let inner = format!("{path}.{name}");
        match properties.and_then(|p| p.get(name)) {
            Some(schema) => at(schema, field, &inner)?,
            None => {
                if let Some(others) = schema.get("additionalProperties") {
                    at(others, field, &inner)?;
                }
            }
        }
    }
    Ok(())
}
