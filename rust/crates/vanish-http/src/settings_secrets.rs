//! The secrets kept beside `settings.json` instead of in it. Mirrors `settingsSecrets.ts`,
//! `mcpServerSecrets.ts` and the secret handling of `serverSettings.ts`, on the settings JSON.

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value};
use url::Url;

use crate::mcp_secrets::{self, b64};
use crate::secrets::{SecretError, SecretStore};

/// What a client is shown, and sends back, for a secret that is stored.
pub const REDACTED: &str = "\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}";

/// The one provider driver with a secret setting; Codex and Claude sign in on their own.
const PROVIDER_FIELDS: (&str, &[&str]) = ("antigravity", &["apiKey"]);
const SOURCE_CONTROL_FIELDS: (&str, &[&str]) = ("github", &["tokens", "signIns"]);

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

pub(crate) fn is_reference(value: &Value) -> bool {
    value.get("provider").is_some_and(Value::is_string)
        && value.get("reference").is_some_and(Value::is_string)
}

fn host_key(host: &str) -> String {
    host.trim().to_lowercase()
}

/// Every object holding secret fields, with the fields and how its slots are named.
fn field_groups(
    settings: &mut Value,
    mut visit: impl FnMut(&mut Map<String, Value>, &[&str], &dyn Fn(&str, Option<&str>) -> String),
) {
    let suffix = |host: Option<&str>| {
        host.map_or(String::new(), |host| format!("-{}", b64(host.as_bytes())))
    };
    let enc = |text: &str| b64(text.as_bytes());
    let Some(settings) = settings.as_object_mut() else {
        return;
    };
    for (key, section) in settings.iter_mut() {
        match (key.as_str(), section) {
            ("providerInstances", Value::Object(instances)) => {
                for (id, instance) in instances {
                    if instance["driver"] != PROVIDER_FIELDS.0 {
                        continue;
                    }
                    if let Some(config) = instance.get_mut("config").and_then(Value::as_object_mut)
                    {
                        visit(config, PROVIDER_FIELDS.1, &|field, host| {
                            format!(
                                "provider-config-{}-{}-{}{}",
                                enc(id),
                                enc(PROVIDER_FIELDS.0),
                                enc(field),
                                suffix(host)
                            )
                        });
                    }
                }
            }
            ("sourceControlHosts", Value::Object(kinds)) => {
                for (kind, fields) in kinds {
                    if kind == SOURCE_CONTROL_FIELDS.0
                        && let Some(fields) = fields.as_object_mut()
                    {
                        visit(fields, SOURCE_CONTROL_FIELDS.1, &|field, host| {
                            let host = host.map(host_key);
                            format!(
                                "source-control-{}-{}{}",
                                enc(kind),
                                enc(field),
                                suffix(host.as_deref())
                            )
                        });
                    }
                }
            }
            ("usageLimitSources", Value::Object(sources)) => {
                for (id, source) in sources {
                    if let Some(source) = source.as_object_mut() {
                        visit(source, &["managementKey"], &|field, host| match host {
                            None => format!("usage-limit-source-{}", enc(id)),
                            Some(_) => format!(
                                "usage-limit-source-{}-{}{}",
                                enc(id),
                                enc(field),
                                suffix(host)
                            ),
                        });
                    }
                }
            }
            ("textGenerators", Value::Object(generators)) => {
                for (id, generator) in generators {
                    if let Some(generator) = generator.as_object_mut() {
                        visit(generator, &["apiKey"], &|field, host| {
                            format!("text-generator-{}-{}{}", enc(id), enc(field), suffix(host))
                        });
                    }
                }
            }
            (section @ ("easDeviceHosts" | "simlockDeviceHosts"), Value::Array(hosts)) => {
                // Separate prefixes: an Expo and a Simlock host may share an id.
                let (prefix, field): (_, &[&str]) = if section == "easDeviceHosts" {
                    ("device-host", &["accessToken"])
                } else {
                    ("simlock-device-host", &["agentToken"])
                };
                for host in hosts {
                    let Some(host) = host.as_object_mut() else {
                        continue;
                    };
                    let id = host
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned();
                    visit(host, field, &|field, server| {
                        format!("{prefix}-{}-{}{}", enc(&id), enc(field), suffix(server))
                    });
                }
            }
            _ => {}
        }
    }
}

/// Replaces each secret with what `map` answers: the text to keep, and whether it stands for a
/// stored value. Fields naming a provider's secret are left alone.
pub fn map_secrets(settings: &mut Value, mut map: impl FnMut(&Slot<'_>) -> (String, bool)) {
    field_groups(settings, |fields, secret_fields, name| {
        for field in secret_fields {
            let Some(value) = fields.get_mut(*field) else {
                continue;
            };
            if is_reference(value) {
                continue;
            }
            let mut apply = |host: Option<&str>, text: &str| {
                let (text, redacted) = map(&Slot {
                    name: name(field, host),
                    kind: Kind::Field,
                    value: text,
                    redacted: text == REDACTED,
                    sensitive: true,
                });
                if redacted { REDACTED.to_owned() } else { text }
            };
            match value {
                Value::String(text) => *text = apply(None, text),
                // A value per server host.
                Value::Object(hosts) => {
                    let mut next = Map::new();
                    for (host, entry) in std::mem::take(hosts) {
                        let host = host_key(&host);
                        match entry {
                            Value::String(text) => {
                                let text = apply(Some(&host), &text);
                                next.insert(host, text.into());
                            }
                            entry if is_reference(&entry) => {
                                next.insert(host, entry);
                            }
                            _ => {}
                        }
                    }
                    *hosts = next;
                }
                _ => {}
            }
        }
    });

    for_environment(settings, |instance, variables| {
        for variable in variables {
            let Some(variable) = variable.as_object_mut() else {
                continue;
            };
            let reference = variable
                .get("value")
                .is_some_and(|value| !value.is_string());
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
                redacted: !reference && redacted,
                sensitive: variable.get("sensitive") == Some(&Value::Bool(true)),
            });
            // A reference is not itself secret and stays as it is.
            if !reference {
                variable.insert("value".into(), text.into());
                if redacted {
                    variable.insert("valueRedacted".into(), true.into());
                }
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

/// Replaces what every secret field holds, literal or reference. Environment variables are not
/// visited.
fn map_values(settings: &mut Value, mut map: impl FnMut(&mut Value, &str)) {
    field_groups(settings, |fields, secret_fields, name| {
        for field in secret_fields {
            let Some(value) = fields.get_mut(*field) else {
                continue;
            };
            match value {
                Value::Object(hosts)
                    if !(hosts.contains_key("provider") && hosts.contains_key("reference")) =>
                {
                    for (host, entry) in hosts {
                        if entry.is_string() || is_reference(entry) {
                            map(entry, &name(field, Some(&host_key(host))));
                        }
                    }
                }
                value if value.is_string() || is_reference(value) => map(value, &name(field, None)),
                _ => {}
            }
        }
    });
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

/// Unsets every reference to a secret provider that `current` has and `next` dropped.
#[must_use]
pub fn without_removed_provider_references(current: &Value, next: &Value) -> Value {
    let providers = |value: &Value| {
        value
            .get("secretProviders")
            .and_then(Value::as_object)
            .cloned()
    };
    let kept = providers(next).unwrap_or_default();
    let removed: HashSet<String> = providers(current)
        .unwrap_or_default()
        .keys()
        .filter(|id| !kept.contains_key(*id))
        .cloned()
        .collect();
    let mut next = next.clone();
    if removed.is_empty() {
        return next;
    }
    let is_removed = |value: &Value| {
        is_reference(value)
            && value["provider"]
                .as_str()
                .is_some_and(|provider| removed.contains(provider))
    };
    map_values(&mut next, |value, _| {
        if is_removed(value) {
            *value = "".into();
        }
    });
    for_environment(&mut next, |_, variables| {
        variables.retain(|variable| !is_removed(&variable["value"]));
    });
    next
}

/// Clears a kept secret whose address changed: a saved secret goes only where it was saved for.
#[must_use]
pub fn without_redirected(current: &Value, next: &Value) -> Value {
    // Two spellings of one address are the same destination.
    let destination = |url: &Value| match url.as_str().and_then(|text| Url::parse(text).ok()) {
        Some(mut url) => {
            let path = url.path().trim_end_matches('/').to_owned();
            url.set_path(&path);
            Value::from(url.as_str())
        }
        None => url.clone(),
    };
    let rebind = |entry: &mut Value, previous: &Value, secret: &str, url: &str| {
        let kept = entry[secret] == REDACTED
            || (is_reference(&entry[secret])
                && is_reference(&previous[secret])
                && entry[secret]["provider"] == previous[secret]["provider"]
                && entry[secret]["reference"] == previous[secret]["reference"]);
        if previous.is_object() && kept && destination(&previous[url]) != destination(&entry[url]) {
            entry[secret] = "".into();
        }
    };
    let mut next = next.clone();
    for (section, secret, url) in [
        ("usageLimitSources", "managementKey", "url"),
        ("textGenerators", "apiKey", "baseUrl"),
    ] {
        let entries = next.get_mut(section).and_then(Value::as_object_mut);
        for (id, entry) in entries.into_iter().flatten() {
            rebind(entry, &current[section][id], secret, url);
        }
    }
    let hosts = next
        .get_mut("simlockDeviceHosts")
        .and_then(Value::as_array_mut);
    for host in hosts.into_iter().flatten() {
        let previous = current["simlockDeviceHosts"]
            .as_array()
            .and_then(|hosts| hosts.iter().find(|previous| previous["id"] == host["id"]));
        if let Some(previous) = previous {
            rebind(host, previous, "agentToken", "gatewayUrl");
        }
    }
    next
}

/// A client sends the stored marker back for a reference it was shown as saved; keep the
/// reference.
#[must_use]
pub fn with_echoed_references(current: &Value, next: &Value) -> Value {
    let mut references = HashMap::new();
    map_values(&mut current.clone(), |value, name| {
        if is_reference(value) {
            references.insert(name.to_owned(), value.clone());
        }
    });
    let mut next = next.clone();
    map_values(&mut next, |value, name| {
        if *value == REDACTED
            && let Some(reference) = references.get(name)
        {
            *value = reference.clone();
        }
    });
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
    let mut settings = with_echoed_references(current, next);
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

/// The values the store held before [`apply`].
pub struct Undo(Vec<(String, Option<Vec<u8>>)>);

impl Undo {
    /// Puts the store back, when the settings file could not be written.
    pub fn roll_back(self, store: &SecretStore) {
        for (name, value) in self.0.into_iter().rev() {
            let restored = match value {
                Some(value) => store.set(&name, &value),
                None => store.remove(&name),
            };
            if let Err(error) = restored {
                tracing::warn!(%error, "failed to roll back a settings secret");
            }
        }
    }
}

/// Applies the changes, all or none.
pub fn apply(store: &SecretStore, changes: &[Change]) -> Result<Undo, SecretError> {
    // Every copy reads its source first, so that a rename that swaps two names moves both.
    let mut sources = HashMap::new();
    for change in changes {
        if let Change::Copy { name, from } = change {
            sources.insert(name, store.get(from)?);
        }
    }
    let mut undo = Undo(Vec::new());
    let applied = (|| {
        for change in changes {
            let value = match change {
                Change::Write { value, .. } => Some(value.clone().into_bytes()),
                // With nothing to copy the target is removed: its value belonged to other settings.
                Change::Copy { name, .. } => sources.get(name).cloned().flatten(),
                Change::Remove { .. } => None,
            };
            let name = change.name();
            undo.0.push((name.to_owned(), store.get(name)?));
            match value {
                Some(value) => store.set(name, &value)?,
                None => store.remove(name)?,
            }
        }
        Ok(())
    })();
    match applied {
        Ok(()) => Ok(undo),
        Err(error) => {
            undo.roll_back(store);
            Err(error)
        }
    }
}
