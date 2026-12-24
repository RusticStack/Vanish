//! The text of what a page logs, as Playwright writes it.

use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RemoteObject {
    #[serde(rename = "type")]
    kind: String,
    subtype: Option<String>,
    #[serde(default, deserialize_with = "present")]
    value: Option<Value>,
    unserializable_value: Option<String>,
    description: Option<String>,
    preview: Option<Preview>,
    pub(super) object_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Preview {
    #[serde(default)]
    properties: Vec<Property>,
}

#[derive(Debug, Deserialize)]
struct Property {
    name: String,
    #[serde(default)]
    value: String,
}

/// Tells `null` from nothing.
fn present<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(from).map(Some)
}

impl RemoteObject {
    pub(super) fn text(&self) -> String {
        if self.subtype.as_deref() == Some("node") {
            return "JSHandle@node".to_owned();
        }
        if self.kind == "undefined" {
            return "undefined".to_owned();
        }
        if let Some(value) = &self.value {
            return match value {
                Value::String(text) => text.clone(),
                value => value.to_string(),
            };
        }
        if let Some(value) = &self.unserializable_value {
            return value.clone();
        }
        let description = self.description.clone().unwrap_or_default();
        let Some(preview) = &self.preview else {
            return description;
        };
        if description == "Object" {
            let entries: Vec<String> = preview
                .properties
                .iter()
                .map(|property| format!("{}: {}", property.name, property.value))
                .collect();
            return format!("{{{}}}", entries.join(", "));
        }
        if self.subtype.as_deref() == Some("array") {
            return sparse_array(&preview.properties);
        }
        description
    }
}

fn sparse_array(properties: &[Property]) -> String {
    let mut entries: Vec<(u64, &str)> = properties
        .iter()
        .filter_map(|property| Some((property.name.parse().ok()?, property.value.as_str())))
        .collect();
    entries.sort_by_key(|(index, _)| *index);
    let mut next = 0;
    let mut tokens = Vec::new();
    for (index, value) in entries {
        match index.saturating_sub(next) {
            0 => {}
            1 => tokens.push("empty".to_owned()),
            empty => tokens.push(format!("empty x {empty}")),
        }
        tokens.push(value.to_owned());
        next = index + 1;
    }
    format!("[{}]", tokens.join(", "))
}
