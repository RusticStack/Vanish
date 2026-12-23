//! MCP elicitations: how to describe one to the user and how to answer it.

use std::sync::LazyLock;

use regex_lite::Regex;
use serde_json::{Map, Value, json};

use crate::event::{ApprovalOption, Decision};

#[expect(clippy::unwrap_used, reason = "the patterns are constants")]
static ONCE_CHOICE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^(?:once|accept|approve|allow)(?:[_\s-]*(?:once(?:[_\s-]*only)?|this[_\s-]*time))?$",
    )
    .unwrap()
});
#[expect(clippy::unwrap_used, reason = "the patterns are constants")]
static CHATGPT_APP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^Allow ChatGPT to use (.+?)\?$").unwrap());

/// The persistence a word in a choice asks for.
fn persistence(value: &str) -> Option<Decision> {
    let value = value.to_lowercase();
    if value.contains("session") {
        return Some(Decision::AcceptForSession);
    }
    ["always", "permanent", "forever", "persistent"]
        .iter()
        .any(|word| value.contains(word))
        .then_some(Decision::AcceptAlways)
}

fn form(params: &Value) -> Option<&Value> {
    (params["mode"] != "url")
        .then(|| &params["requestedSchema"])
        .filter(|schema| schema.is_object())
}

fn fields(form: Option<&Value>) -> impl Iterator<Item = (&String, &Value)> {
    form.and_then(|form| form["properties"].as_object())
        .into_iter()
        .flatten()
}

/// A field's choices as (value, label).
fn choices(field: &Value) -> Vec<(&str, Option<&str>)> {
    if let Some(options) = field["oneOf"].as_array() {
        return options
            .iter()
            .filter_map(|option| Some((option["const"].as_str()?, option["title"].as_str())))
            .collect();
    }
    field["enum"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .filter_map(|(index, value)| Some((value.as_str()?, field["enumNames"][index].as_str())))
        .collect()
}

fn is_persistence_field(key: &str, field: &Value) -> bool {
    persistence(key).is_some()
        || key.eq_ignore_ascii_case("persist")
        || [&field["title"], &field["description"]]
            .iter()
            .any(|text| text.as_str().and_then(persistence).is_some())
}

/// The response to an elicitation for the user's `decision`.
pub(crate) fn response(params: &Value, decision: Decision) -> Value {
    match decision {
        Decision::Decline => return json!({ "action": "decline" }),
        Decision::Cancel => return json!({ "action": "cancel" }),
        _ => {}
    }
    // A URL elicitation cannot be answered here. `decline` would read as the user's refusal,
    // and Codex's browser plugin saves that as a site denial; `cancel` saves nothing.
    if params["mode"] == "url" {
        return json!({ "action": "cancel" });
    }
    let persist = match decision {
        Decision::AcceptForSession => Some("session"),
        Decision::AcceptAlways => Some("always"),
        _ => None,
    };
    let form = form(params);
    let mut content = Map::new();
    for (key, field) in fields(form) {
        let chosen = choices(field).into_iter().find(|(value, _)| match persist {
            Some(_) => persistence(value) == Some(decision),
            None => ONCE_CHOICE.is_match(value.trim()) && persistence(value).is_none(),
        });
        if let Some((value, _)) = chosen {
            content.insert(key.clone(), value.into());
        } else if field["type"] == "boolean" && is_persistence_field(key, field) {
            content.insert(key.clone(), (decision == Decision::AcceptAlways).into());
        } else if !field["default"].is_null() {
            content.insert(key.clone(), field["default"].clone());
        }
    }
    let missing = form
        .and_then(|form| form["required"].as_array())
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .any(|key| !content.contains_key(key));
    if missing {
        return json!({ "action": "cancel" });
    }
    let mut response = json!({ "action": "accept" });
    if let Some(persist) = persist {
        response["_meta"] = json!({ "persist": persist });
    }
    if form.is_some() {
        response["content"] = content.into();
    }
    response
}

/// Whether the user can accept this elicitation at all.
pub(crate) fn can_accept(params: &Value) -> bool {
    response(params, Decision::Accept)["action"] == "accept"
}

/// The app the elicitation speaks for, and the buttons to offer.
pub(crate) fn describe(params: &Value) -> (String, Vec<ApprovalOption>) {
    let meta = &params["_meta"];
    let message = params["message"].as_str().unwrap_or_default();
    let app_name = [
        &meta["app_name"],
        &meta["appName"],
        &meta["app"],
        &meta["target"]["app"],
        &meta["target"]["name"],
        &meta["tool_params"]["app_name"],
        &meta["tool_params"]["app"],
    ]
    .into_iter()
    .find_map(Value::as_str)
    .or_else(|| {
        CHATGPT_APP
            .captures(message)
            .and_then(|captures| captures.get(1))
            .map(|name| name.as_str())
    })
    .or_else(|| meta["connector_name"].as_str())
    .or_else(|| meta["connectorName"].as_str())
    .or_else(|| params["serverName"].as_str())
    .unwrap_or_default()
    .to_owned();

    // The label of each persistence on offer; empty takes the default wording.
    let mut session: Option<String> = None;
    let mut always: Option<String> = None;
    let mut offer = |decision: Decision, label: &str| match decision {
        Decision::AcceptForSession => session = Some(label.to_owned()),
        _ => always = Some(label.to_owned()),
    };
    let persist = &meta["persist"];
    for value in persist.as_str().into_iter().chain(
        persist
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str),
    ) {
        if let Some(decision) = persistence(value) {
            offer(decision, "");
        }
    }
    if meta["allowPersistentApproval"] == true {
        offer(Decision::AcceptAlways, "");
    }
    for (key, field) in fields(form(params)) {
        for (value, label) in choices(field) {
            if let Some(decision) = persistence(value) {
                offer(decision, label.unwrap_or_default());
            }
        }
        if field["type"] == "boolean" && is_persistence_field(key, field) {
            offer(
                Decision::AcceptAlways,
                field["title"].as_str().unwrap_or_default(),
            );
        }
    }

    let option = |decision, label: &str| ApprovalOption {
        decision,
        label: label.to_owned(),
        warning: None,
    };
    let mut options = vec![
        option(Decision::Cancel, "Cancel"),
        option(Decision::Decline, "Decline"),
    ];
    for (decision, label, fallback) in [
        (
            Decision::AcceptForSession,
            session,
            "Always allow this session",
        ),
        (Decision::AcceptAlways, always, "Always allow"),
    ] {
        if let Some(label) = label
            && response(params, decision)["action"] == "accept"
        {
            let label = if label.is_empty() { fallback } else { &label };
            options.push(option(decision, label));
        }
    }
    options.push(option(Decision::Accept, "Approve"));
    (app_name, options)
}

/// The tool a confirmation is about, when Codex lets "always" be remembered for it.
pub(crate) fn persistable_tool(params: &Value) -> Option<&str> {
    let meta = &params["_meta"];
    let tool = meta["tool_name"].as_str()?;
    let valid_name = (1..=128).contains(&tool.len())
        && tool
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-');
    let always = meta["persist"]
        .as_array()
        .is_some_and(|values| values.iter().any(|value| value == "always"));
    let form = form(params)?;
    let empty_form = fields(Some(form)).next().is_none()
        && form["required"].as_array().is_none_or(Vec::is_empty);
    (meta["codex_approval_kind"] == "mcp_tool_call" && valid_name && always && empty_form)
        .then_some(tool)
}
