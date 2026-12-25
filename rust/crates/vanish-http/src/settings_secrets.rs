//! The secrets kept beside `settings.json` instead of in it. Works on the settings JSON.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use crate::mcp_secrets::{self, b64};
use crate::secrets::{SecretError, SecretStore};

/// What a client is shown, and sends back, for a secret that is stored.
pub const REDACTED: &str = "\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}";

/// The one provider driver with a secret setting; Codex and Claude sign in on their own.
const PROVIDER_FIELD: (&str, &str) = ("antigravity", "apiKey");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Field,
    Environment,
}

/// One place settings can hold a secret. It has no `Debug`: `value` may be the secret.
pub struct Slot<'a> {
    pub name: String,
    pub kind: Kind,
    pub value: &'a str,
    pub redacted: bool,
    pub sensitive: bool,
}

fn for_provider_field(settings: &mut Value, mut visit: impl FnMut(&str, &mut String)) {
    let instances = settings
        .get_mut("providerInstances")
        .and_then(Value::as_object_mut);
    for (id, instance) in instances.into_iter().flatten() {
        if instance["driver"] == PROVIDER_FIELD.0
            && let Some(Value::String(text)) = instance
                .get_mut("config")
                .and_then(|config| config.get_mut(PROVIDER_FIELD.1))
        {
            visit(id, text);
        }
    }
}

/// Replaces each secret with what `map` answers: the text to keep, and whether it stands for a
/// stored value.
pub fn map_secrets(settings: &mut Value, mut map: impl FnMut(&Slot<'_>) -> (String, bool)) {
    for_provider_field(settings, |instance, text| {
        let [id, driver, field] =
            [instance, PROVIDER_FIELD.0, PROVIDER_FIELD.1].map(|part| b64(part.as_bytes()));
        let (next, redacted) = map(&Slot {
            name: format!("provider-config-{id}-{driver}-{field}"),
            kind: Kind::Field,
            value: text,
            redacted: text == REDACTED,
            sensitive: true,
        });
        *text = if redacted { REDACTED.to_owned() } else { next };
    });

    for_environment(settings, |instance, variables| {
        for variable in variables {
            let Some(variable) = variable.as_object_mut() else {
                continue;
            };
            let redacted = variable.remove("valueRedacted") == Some(Value::Bool(true));
            let name = variable
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let (text, redacted) = map(&Slot {
                name: format!(
                    "provider-env-{}-{}",
                    b64(instance.as_bytes()),
                    b64(name.as_bytes())
                ),
                kind: Kind::Environment,
                value: variable
                    .get("value")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
                redacted,
                sensitive: variable.get("sensitive") == Some(&Value::Bool(true)),
            });
            variable.insert("value".into(), text.into());
            if redacted {
                variable.insert("valueRedacted".into(), true.into());
            }
        }
    });
}

fn for_environment(settings: &mut Value, mut visit: impl FnMut(&str, &mut Vec<Value>)) {
    let instances = settings
        .get_mut("providerInstances")
        .and_then(Value::as_object_mut);
    for (id, instance) in instances.into_iter().flatten() {
        if let Some(variables) = instance
            .get_mut("environment")
            .and_then(Value::as_array_mut)
        {
            visit(id, variables);
        }
    }
}

/// What a client may be sent: no secret, only whether one is stored.
#[must_use]
pub fn redact(settings: &Value) -> Value {
    let mut settings = settings.clone();
    map_secrets(&mut settings, |slot| {
        if slot.sensitive {
            (String::new(), slot.redacted || !slot.value.is_empty())
        } else {
            (slot.value.to_owned(), false)
        }
    });
    mcp_secrets::redact(&mut settings);
    settings
}

/// `settings` with stored secrets filled in, for the server's own use.
pub fn materialize(settings: &Value, store: &SecretStore) -> Result<Value, SecretError> {
    let mut wanted = Vec::new();
    map_secrets(&mut settings.clone(), |slot| {
        if slot.sensitive && slot.redacted {
            wanted.push(slot.name.clone());
        }
        (slot.value.to_owned(), slot.redacted)
    });
    let mut stored = HashMap::new();
    for name in wanted.into_iter().chain(mcp_secrets::names(settings)) {
        if let Some(value) = store.get(&name)? {
            stored.insert(name, String::from_utf8_lossy(&value).into_owned());
        }
    }
    let mut full = settings.clone();
    map_secrets(&mut full, |slot| {
        let value = if slot.sensitive && slot.redacted {
            stored.get(&slot.name).cloned().unwrap_or_default()
        } else {
            slot.value.to_owned()
        };
        (
            value,
            slot.sensitive && slot.kind == Kind::Environment && slot.redacted,
        )
    });
    mcp_secrets::materialize(&mut full, &stored);
    Ok(full)
}

/// On load: moves secrets typed into the file's fields to the store, and stops the file from
/// claiming an MCP secret that is not there.
#[must_use]
pub fn move_inline(settings: &Value, store: &SecretStore) -> Value {
    let mut next = settings.clone();
    map_secrets(&mut next, |slot| {
        let typed = slot.kind == Kind::Field && !slot.redacted && !slot.value.is_empty();
        if typed {
            match store.set(&slot.name, slot.value.as_bytes()) {
                Ok(()) => return (String::new(), true),
                Err(error) => {
                    tracing::warn!(%error, "failed to move a settings secret into the secret store");
                }
            }
        }
        (slot.value.to_owned(), slot.redacted)
    });
    // A failed read counts as stored.
    let stored: HashSet<String> = mcp_secrets::names(&next)
        .into_iter()
        .filter(|name| !matches!(store.get(name), Ok(None)))
        .collect();
    let missing = mcp_secrets::forget_missing(&mut next, &stored);
    if !missing.is_empty() {
        tracing::warn!(variables = ?missing, "MCP server secrets missing from the secret store");
    }
    next
}

/// One change to the secret store. It has no `Debug`.
#[derive(Clone)]
pub enum Change {
    Write {
        name: String,
        value: String,
    },
    /// A renamed MCP server or variable: the value moves to the new name.
    Copy {
        name: String,
        from: String,
    },
    Remove {
        name: String,
    },
}

impl Change {
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::Write { name, .. } | Self::Copy { name, .. } | Self::Remove { name } => name,
        }
    }
}

/// What to write to the file, and to the store, when settings change from `current` to `next`.
#[must_use]
pub fn plan(current: &Value, next: &Value) -> (Value, Vec<Change>) {
    // Only sensitive rows own a stored secret.
    let mut previous = Vec::new();
    let mut inline = HashMap::new();
    map_secrets(&mut current.clone(), |slot| {
        if slot.sensitive {
            previous.push(slot.name.clone());
            if !slot.redacted && !slot.value.is_empty() {
                inline.insert(slot.name.clone(), slot.value.to_owned());
            }
        }
        (slot.value.to_owned(), slot.redacted)
    });
    let mut changes = Vec::new();
    let mut claimed = HashSet::new();
    let mut kept = HashSet::new();
    let mut written = HashSet::new();
    let mut inline_writes = HashMap::new();
    let mut settings = next.clone();
    map_secrets(&mut settings, |slot| {
        let name = slot.name.clone();
        if !slot.sensitive {
            changes.push(Change::Remove { name });
            return (slot.value.to_owned(), false);
        }
        if slot.redacted {
            kept.insert(name.clone());
            claimed.insert(name.clone());
            if let Some(value) = inline.get(&name) {
                inline_writes.insert(name, value.clone());
            }
            return (String::new(), true);
        }
        if slot.value.is_empty() {
            changes.push(Change::Remove { name });
            return (String::new(), false);
        }
        claimed.insert(name.clone());
        written.insert(name.clone());
        changes.push(Change::Write {
            name,
            value: slot.value.to_owned(),
        });
        (String::new(), true)
    });
    // An inline value only moves to the store when no row of this save replaces it.
    for (name, value) in inline_writes {
        if !written.contains(&name) {
            changes.push(Change::Write { name, value });
        }
    }
    for name in previous {
        if !claimed.contains(&name) && !changes.iter().any(|change| change.name() == name) {
            changes.push(Change::Remove { name });
        }
    }
    // A redacted row still claims its stored secret, so a duplicate row must not remove it.
    changes
        .retain(|change| matches!(change, Change::Write { .. }) || !kept.contains(change.name()));
    changes.extend(mcp_secrets::plan(current, &mut settings));
    (settings, changes)
}
