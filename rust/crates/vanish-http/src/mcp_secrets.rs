//! Sensitive variables of MCP servers: stored in the secret store, shown as
//! `{"value": "", "valueRedacted": true}`, and kept when that is sent back. Servers sit in the
//! environment's `mcpServers` and in each project's overrides.

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value, json};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use crate::settings_secrets::Change;

/// How a name the user typed becomes part of a secret's file name.
pub(crate) fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Where a variable is.
struct Site<'a> {
    project: Option<&'a str>,
    server: &'a str,
    kind: &'static str,
}

impl Site<'_> {
    fn secret_name(&self, server: &str, variable: &str) -> String {
        let owner = self.project.map_or_else(
            || "env".to_owned(),
            |id| format!("project-{}", b64(id.as_bytes())),
        );
        format!(
            "mcp-{owner}-{}-{}-{}",
            b64(server.as_bytes()),
            self.kind,
            b64(variable.as_bytes())
        )
    }
}

/// Visits every variable. An OAuth client secret is visited as a header named `clientSecret`.
fn visit_server(
    project: Option<&str>,
    server: &str,
    entry: &mut Value,
    visit: &mut impl FnMut(&Site<'_>, &mut Map<String, Value>),
) {
    let Some(transport) = entry.get_mut("transport") else {
        return;
    };
    let mut site = Site {
        project,
        server,
        kind: "env",
    };
    let stdio = transport["type"] == "stdio";
    let list = if stdio { "env" } else { "headers" };
    site.kind = if stdio { "env" } else { "header" };
    for variable in transport
        .get_mut(list)
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        if let Some(variable) = variable.as_object_mut() {
            visit(&site, variable);
        }
    }
    if stdio {
        return;
    }
    site.kind = "oauth";
    let secret = transport
        .get_mut("oauth")
        .and_then(|oauth| oauth.get_mut("clientSecret"))
        .and_then(Value::as_object_mut);
    if let Some(secret) = secret {
        secret.insert("name".into(), "clientSecret".into());
        if let Some(stored_as) = secret.get_mut("storedAs").and_then(Value::as_object_mut) {
            stored_as.insert("variable".into(), "clientSecret".into());
        }
        visit(&site, secret);
        secret.remove("name");
        if let Some(stored_as) = secret.get_mut("storedAs").and_then(Value::as_object_mut) {
            stored_as.remove("variable");
        }
    }
}

fn visit(settings: &mut Value, mut visit: impl FnMut(&Site<'_>, &mut Map<String, Value>)) {
    let servers = settings
        .get_mut("mcpServers")
        .and_then(Value::as_object_mut);
    for (server, entry) in servers.into_iter().flatten() {
        visit_server(None, server, entry, &mut visit);
    }
    let projects = settings
        .get_mut("projectSettingsOverrides")
        .and_then(Value::as_object_mut);
    for (id, overrides) in projects.into_iter().flatten() {
        let servers = overrides
            .get_mut("mcpServers")
            .and_then(Value::as_object_mut);
        for (server, entry) in servers.into_iter().flatten() {
            visit_server(Some(id), server, entry, &mut visit);
        }
    }
}

fn flag(variable: &Map<String, Value>, key: &str) -> bool {
    variable.get(key) == Some(&Value::Bool(true))
}

fn text<'a>(variable: &'a Map<String, Value>, key: &str) -> &'a str {
    variable
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
}

fn own_name(site: &Site<'_>, variable: &Map<String, Value>) -> String {
    site.secret_name(site.server, text(variable, "name"))
}

pub(crate) fn redact(settings: &mut Value) {
    visit(settings, |_, variable| {
        if !flag(variable, "sensitive") {
            variable.remove("valueRedacted");
            return;
        }
        let stored = !text(variable, "value").is_empty() || flag(variable, "valueRedacted");
        variable.insert("value".into(), "".into());
        if stored {
            variable.insert("valueRedacted".into(), true.into());
        }
    });
}

/// Turns `next` into what is written to the file, and says what the store must do.
pub(crate) fn plan(current: &Value, next: &mut Value) -> Vec<Change> {
    let mut stored: HashMap<String, Map<String, Value>> = HashMap::new();
    visit(&mut current.clone(), |site, variable| {
        if flag(variable, "sensitive") {
            stored.insert(own_name(site, variable), variable.clone());
        }
    });
    let mut changes = Vec::new();
    let mut kept = HashSet::new();
    visit(next, |site, variable| {
        let name = own_name(site, variable);
        let claims_stored = variable.remove("valueRedacted") == Some(Value::Bool(true));
        let stored_as = variable.remove("storedAs");
        if !flag(variable, "sensitive") {
            return;
        }
        let typed = text(variable, "value").to_owned();
        if typed.is_empty() {
            if !claims_stored {
                return;
            }
            // `storedAs` names where the value was before a rename.
            let from = stored_as.map_or_else(
                || name.clone(),
                |from| {
                    site.secret_name(
                        from["server"].as_str().unwrap_or_default(),
                        from["variable"].as_str().unwrap_or_default(),
                    )
                },
            );
            let Some(previous) = stored.get(&from) else {
                return;
            };
            kept.insert(name.clone());
            let inline = text(previous, "value");
            if !flag(previous, "valueRedacted") && !inline.is_empty() {
                changes.push(Change::Write {
                    name,
                    value: inline.to_owned(),
                });
            } else if from != name {
                changes.push(Change::Copy { name, from });
            }
        } else {
            kept.insert(name.clone());
            changes.push(Change::Write { name, value: typed });
        }
        variable.insert("value".into(), "".into());
        variable.insert("valueRedacted".into(), true.into());
    });
    changes.extend(
        stored
            .into_keys()
            .filter(|name| !kept.contains(name))
            .map(|name| Change::Remove { name }),
    );
    changes
}

/// Empties the flag of each variable with no stored secret, and returns `server variable` for
/// each. A server renamed by hand in the file leaves its secrets under the old name.
pub(crate) fn forget_missing(settings: &mut Value, stored: &HashSet<String>) -> Vec<String> {
    let mut missing = Vec::new();
    visit(settings, |site, variable| {
        // A value typed into the file is kept as written.
        if flag(variable, "sensitive")
            && flag(variable, "valueRedacted")
            && text(variable, "value").is_empty()
            && !stored.contains(&own_name(site, variable))
        {
            missing.push(format!("{} {}", site.server, text(variable, "name")));
            variable.remove("valueRedacted");
            variable.insert("value".into(), json!(""));
        }
    });
    missing
}

/// The secrets [`materialize`] needs.
pub(crate) fn names(settings: &Value) -> Vec<String> {
    let mut names = Vec::new();
    visit(&mut settings.clone(), |site, variable| {
        if flag(variable, "sensitive")
            && flag(variable, "valueRedacted")
            && text(variable, "value").is_empty()
        {
            names.push(own_name(site, variable));
        }
    });
    names
}

/// Fills stored values back in. A value typed into the file wins.
pub(crate) fn materialize(settings: &mut Value, secrets: &HashMap<String, String>) {
    if secrets.is_empty() {
        return;
    }
    visit(settings, |site, variable| {
        if flag(variable, "sensitive")
            && flag(variable, "valueRedacted")
            && text(variable, "value").is_empty()
        {
            let value = secrets.get(&own_name(site, variable)).cloned();
            variable.insert("value".into(), value.unwrap_or_default().into());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings_secrets::{Kind, map_secrets, redact as redact_all};

    /// The recorded server also kept secrets of source control hosts and text generators, which
    /// Vanish has not.
    fn without_what_went(value: &mut Value) {
        match value {
            Value::Object(members) => {
                members.shift_remove("sourceControlHosts");
                members.shift_remove("textGenerators");
                members.values_mut().for_each(without_what_went);
            }
            Value::Array(members) => {
                members.retain(|member| {
                    let name = member["secretName"].as_str().unwrap_or_default();
                    !name.starts_with("source-control-") && !name.starts_with("text-generator-")
                });
                members.iter_mut().for_each(without_what_went);
            }
            _ => {}
        }
    }

    fn fixture() -> Value {
        let mut fixture =
            serde_json::from_str(include_str!("../tests/fixtures/settings-secrets.json")).unwrap();
        without_what_went(&mut fixture);
        fixture
    }

    #[test]
    fn matches_the_original() {
        let fixture = fixture();
        let current = &fixture["current"];
        let next = &fixture["next"];

        let mut slots = Vec::new();
        map_secrets(&mut current.clone(), |slot| {
            slots.push(format!(
                "{} {:?} {} {} {}",
                slot.name, slot.kind, slot.value, slot.redacted, slot.sensitive
            ));
            (slot.value.to_owned(), slot.redacted)
        });
        let mut expected: Vec<String> = fixture["slots"]
            .as_array()
            .unwrap()
            .iter()
            .map(|slot| {
                let kind = if slot["kind"] == "field" {
                    Kind::Field
                } else {
                    Kind::Environment
                };
                format!(
                    "{} {kind:?} {} {} {}",
                    slot["secretName"].as_str().unwrap(),
                    slot["value"].as_str().unwrap(),
                    slot["redacted"],
                    slot["sensitive"]
                )
            })
            .collect();
        slots.sort();
        expected.sort();
        assert_eq!(slots, expected);

        assert_eq!(redact_all(current), fixture["redacted"]);

        let mut wanted = names(current);
        let mut expected: Vec<String> =
            serde_json::from_value(fixture["mcpNames"].clone()).unwrap();
        let first = expected[0].clone();
        wanted.sort();
        expected.sort();
        assert_eq!(wanted, expected);

        // The fixture numbers the stored values in the order of its own names.
        let stored: HashMap<String, String> = fixture["mcpNames"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(index, name)| (name.as_str().unwrap().to_owned(), format!("stored-{index}")))
            .collect();
        let mut full = current.clone();
        materialize(&mut full, &stored);
        assert_eq!(full, fixture["mcpMaterialized"]);

        let mut forgotten = current.clone();
        let missing = forget_missing(&mut forgotten, &HashSet::from([first]));
        assert_eq!(forgotten, fixture["mcpForgotten"]["settings"]);
        assert_eq!(
            missing.len(),
            fixture["mcpForgotten"]["missing"].as_array().unwrap().len()
        );

        let mut planned = next.clone();
        let changes = plan(current, &mut planned);
        assert_eq!(planned, fixture["mcpPlan"]["settings"]);
        let mut changes: Vec<Value> = changes
            .into_iter()
            .map(|change| match change {
                Change::Write { name, value } => {
                    json!({ "kind": "write", "secretName": name, "value": value })
                }
                Change::Copy { name, from } => {
                    json!({ "kind": "copy", "secretName": name, "from": from })
                }
                Change::Remove { name } => json!({ "kind": "remove", "secretName": name }),
            })
            .collect();
        let mut expected = fixture["mcpPlan"]["changes"].as_array().unwrap().clone();
        changes.sort_by_key(Value::to_string);
        expected.sort_by_key(Value::to_string);
        assert_eq!(changes, expected);
    }
}
