//! What a page logs: its text, as Playwright writes it, and where it comes from.

use serde::Deserialize;
use serde_json::Value;

use crate::text;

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

/// A place in a script or a file. The browser counts from 0.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Source {
    #[serde(default)]
    url: String,
    line_number: Option<i64>,
    column_number: Option<i64>,
}

impl Source {
    /// Its address, line and column, counted from 1 as in an editor.
    pub(super) fn place(&self) -> Option<String> {
        if self.url.is_empty() {
            return None;
        }
        // The browser's own code has no lines: -1.
        let numbers = [self.line_number, self.column_number].into_iter().flatten();
        let numbers = numbers.take_while(|number| *number >= 0);
        let numbers: String = numbers.map(|number| format!(":{}", number + 1)).collect();
        Some(text::address(&self.url) + &numbers)
    }
}

/// The calls that led to a line, the last one first.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Stack {
    call_frames: Vec<Source>,
}

impl Stack {
    pub(super) fn place(self) -> Option<String> {
        self.call_frames.iter().find_map(Source::place)
    }
}

/// An error nobody caught.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Thrown {
    /// "Uncaught", or "Uncaught (in promise)".
    text: String,
    pub(super) exception: Option<RemoteObject>,
    stack_trace: Option<Stack>,
    #[serde(flatten)]
    source: Source,
}

impl Thrown {
    pub(super) fn text(&self) -> String {
        match &self.exception {
            Some(exception) => format!("{} {}", self.text, exception.text()),
            None => self.text.clone(),
        }
    }

    pub(super) fn place(self) -> Option<String> {
        let thrown = self.stack_trace.and_then(Stack::place);
        thrown.or_else(|| self.source.place())
    }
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
