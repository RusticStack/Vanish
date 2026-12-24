//! Password managers that the variables of accounts are read from. Vanish keeps where a secret is,
//! never the secret itself.

use indexmap::IndexMap;
use serde_json::{Value, json};
use vanish_contracts::{
    ClientServerSettingsPatch, ClientServerSettingsPatchSecretProvidersValue, EnvironmentValue,
    SecretProviderConfig, SecretProviderId, SecretProviderKind, ServerSettingsFullWire,
    SettingsSecretValue,
};

/// The only kind that Vanish can read from.
const ONE_PASSWORD: &str = "one_password";
const LONGEST_NAME: usize = 64;
const LONGEST_ACCOUNT: usize = 253;

/// A password manager in the settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Store {
    pub id: String,
    pub label: String,
    /// The 1Password account; `None` for a kind that Vanish does not know.
    pub account: Option<String>,
    /// What reads from it, such as "Claude · Token".
    pub uses: Vec<String>,
}

#[must_use]
pub fn stores(settings: &ServerSettingsFullWire) -> Vec<Store> {
    settings
        .secret_providers
        .iter()
        .map(|(id, store)| Store {
            id: id.as_str().to_owned(),
            label: store.label.clone(),
            account: account(store).map(str::to_owned),
            uses: uses(settings, id.as_str()),
        })
        .collect()
}

fn account(store: &SecretProviderConfig) -> Option<&str> {
    if store.kind.as_str() != ONE_PASSWORD {
        return None;
    }
    let account = store.config.as_ref()?.get("account")?.as_str()?;
    is_account(account).then_some(account)
}

/// Whether the program `op` takes it: a short name, a sign-in address or an id. It becomes an
/// argument of that program, so it never starts with `-`.
fn is_account(text: &str) -> bool {
    text.len() <= LONGEST_ACCOUNT
        && text.starts_with(|first: char| first.is_ascii_alphanumeric())
        && text
            .chars()
            .all(|letter| letter.is_ascii_alphanumeric() || matches!(letter, '.' | '_' | '-'))
}

/// Everything that reads from a password manager, in the order of the settings.
fn uses(settings: &ServerSettingsFullWire, store: &str) -> Vec<String> {
    let mut uses = Vec::new();
    for (id, instance) in &settings.provider_instances {
        let owner = instance
            .display_name
            .as_deref()
            .unwrap_or_else(|| match instance.driver.as_str() {
                "claudeAgent" => "Claude",
                "codex" => "Codex",
                "antigravity" => "Antigravity",
                _ => id.as_str(),
            });
        let fields = instance.config.as_ref().and_then(Value::as_object);
        uses.extend(fields_of(owner, fields.into_iter().flatten(), store));
        for variable in instance.environment.iter().flatten() {
            if let EnvironmentValue::Secret(secret) = &variable.value
                && secret.provider.as_str() == store
            {
                uses.push(format!("{owner} · {}", variable.name));
            }
        }
    }
    for (kind, host) in &settings.source_control_hosts {
        let owner = match kind.as_str() {
            "github" => "GitHub",
            "gitlab" => "GitLab",
            other => other,
        };
        uses.extend(fields_of(owner, host, store));
    }
    for source in settings.usage_limit_sources.values() {
        if is_from(&source.management_key, store) {
            let owner = source.label.as_ref().unwrap_or(&source.url);
            uses.push(format!("{owner} · Management key"));
        }
    }
    for host in &settings.eas_device_hosts {
        if is_from(&host.access_token, store) {
            uses.push(format!("{} · Access token", host.label));
        }
    }
    for host in &settings.simlock_device_hosts {
        if is_from(&host.agent_token, store) {
            uses.push(format!("{} · Agent token", host.label));
        }
    }
    uses
}

fn is_from(value: &SettingsSecretValue, store: &str) -> bool {
    match value {
        SettingsSecretValue::SecretReference(secret) => secret.provider.as_str() == store,
        SettingsSecretValue::Text(_) => false,
    }
}

/// The fields of an account or a host that read from `store`. A field can hold one secret, or one
/// for each host by its name.
fn fields_of<'a>(
    owner: &str,
    fields: impl IntoIterator<Item = (&'a String, &'a Value)>,
    store: &str,
) -> Vec<String> {
    let reads = |value: &Value| {
        value["provider"].as_str() == Some(store) && value["reference"].is_string()
    };
    let mut uses = Vec::new();
    for (field, value) in fields {
        if reads(value) {
            let field = match field.as_str() {
                "accessToken" => "Access token",
                "apiKey" => "API key",
                "apiToken" => "API token",
                "token" => "Token",
                other => other,
            };
            uses.push(format!("{owner} · {field}"));
        } else if let Some(entries) = value.as_object() {
            let hosts = entries.iter().filter(|(_, value)| reads(value));
            uses.extend(hosts.map(|(host, _)| format!("{owner} · {host}")));
        }
    }
    uses
}

/// What is wrong with the fields of the form.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Problem {
    pub name: Option<&'static str>,
    pub account: Option<&'static str>,
}

/// What stops these from being saved. `id` is the password manager they change, if it is not a new
/// one.
#[must_use]
pub fn problem(
    settings: &ServerSettingsFullWire,
    id: Option<&str>,
    name: &str,
    account: &str,
) -> Option<Problem> {
    let (name, account) = (name.trim(), account.trim());
    let stores = &settings.secret_providers;
    let taken = stores
        .iter()
        .any(|(other, store)| Some(other.as_str()) != id && store.label == name)
        || id.is_none() && stores.contains_key(id_for(settings, name).as_str());
    let problem = Problem {
        name: if name.is_empty() {
            Some("Enter a name.")
        } else if name.encode_utf16().count() > LONGEST_NAME {
            Some("Use at most 64 characters.")
        } else if taken {
            Some("A password manager with this name exists.")
        } else {
            None
        },
        account: if account.is_empty() {
            Some("Enter the 1Password account.")
        } else if is_account(account) {
            None
        } else {
            Some("Use the short name, the sign-in address or the ID, without spaces.")
        },
    };
    (problem != Problem::default()).then_some(problem)
}

/// The id of a new password manager. It comes from the name, so that adding one again under its old
/// name brings the variables back that read from it.
fn id_for(settings: &ServerSettingsFullWire, name: &str) -> String {
    let words: Vec<_> = name
        .to_lowercase()
        .split(|letter: char| !letter.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_owned)
        .collect();
    let id: String = words.join("-").chars().take(LONGEST_NAME).collect();
    let id = id.trim_end_matches('-');
    if !id.is_empty() {
        return id.to_owned();
    }
    // A name without Latin letters and digits.
    let mut id = "one-password".to_owned();
    let mut number = 1;
    while settings.secret_providers.contains_key(id.as_str()) {
        number += 1;
        id = format!("one-password-{number}");
    }
    id
}

fn put(
    id: &str,
    store: Option<ClientServerSettingsPatchSecretProvidersValue>,
) -> Result<ClientServerSettingsPatch, String> {
    let id = SecretProviderId::new(id).map_err(|error| error.to_string())?;
    Ok(ClientServerSettingsPatch {
        secret_providers: Some(IndexMap::from([(id, store)])),
        ..ClientServerSettingsPatch::default()
    })
}

/// The patch that adds a password manager, or changes the one with this `id`.
///
/// # Errors
/// What stops it from being saved.
pub fn save(
    settings: &ServerSettingsFullWire,
    id: Option<&str>,
    name: &str,
    account: &str,
) -> Result<ClientServerSettingsPatch, String> {
    if let Some(problem) = problem(settings, id, name, account) {
        let texts: Vec<_> = [problem.name, problem.account]
            .into_iter()
            .flatten()
            .collect();
        return Err(texts.join(" "));
    }
    let store = ClientServerSettingsPatchSecretProvidersValue {
        kind: SecretProviderKind::new(ONE_PASSWORD).map_err(|error| error.to_string())?,
        label: name.trim().to_owned(),
        config: Some(json!({"account": account.trim()})),
    };
    match id {
        Some(id) => put(id, Some(store)),
        None => put(&id_for(settings, name), Some(store)),
    }
}

/// The patch that removes a password manager. What reads from it keeps saying so.
///
/// # Errors
/// That `id` is none.
pub fn remove(id: &str) -> Result<ClientServerSettingsPatch, String> {
    put(id, None)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn settings() -> ServerSettingsFullWire {
        ServerSettingsFullWire {
            secret_providers: serde_json::from_value(json!({
                "personal": {
                    "kind": "one_password",
                    "label": "Personal",
                    "config": {"account": "my.1password.com"},
                },
                "vault": {"kind": "other", "label": "Vault"},
            }))
            .unwrap(),
            provider_instances: serde_json::from_value(json!({
                "claude": {
                    "driver": "claudeAgent",
                    "environment": [
                        {"name": "ANTHROPIC_BASE_URL", "value": "", "sensitive": false,
                         "secret": {"provider": "personal", "reference": "op://a/b/c"}},
                        {"name": "HOME", "value": "x", "sensitive": false},
                    ],
                },
                "antigravity": {
                    "driver": "antigravity",
                    "displayName": "Work",
                    "config": {"apiKey": {"provider": "personal", "reference": "op://a/b/d"}},
                },
            }))
            .unwrap(),
            source_control_hosts: serde_json::from_value(json!({
                "github": {"tokens": {
                    "github.com": {"provider": "personal", "reference": "op://a/b/e"},
                    "git.example.test": "",
                }},
            }))
            .unwrap(),
            ..ServerSettingsFullWire::default()
        }
    }

    #[test]
    fn a_password_manager_names_everything_that_reads_from_it() {
        let stores = stores(&settings());
        assert_eq!(stores[0].account.as_deref(), Some("my.1password.com"));
        assert_eq!(
            stores[0].uses,
            [
                "Claude · ANTHROPIC_BASE_URL",
                "Work · API key",
                "GitHub · github.com",
            ]
        );
        assert_eq!(stores[1].account, None);
        assert!(stores[1].uses.is_empty());
    }

    #[test]
    fn a_new_one_gets_its_id_from_its_name_and_never_replaces_another() {
        let settings = settings();
        let id = |name: &str| {
            let patch = save(&settings, None, name, "work").unwrap();
            let stores = patch.secret_providers.unwrap();
            stores.keys().next().unwrap().as_str().to_owned()
        };
        assert_eq!(id(" Work (EU) "), "work-eu");
        assert_eq!(id("Работа"), "one-password");
        let taken = Some("A password manager with this name exists.");
        for name in ["Personal", "personal!"] {
            let problem = problem(&settings, None, name, "work").unwrap();
            assert_eq!(problem.name, taken);
        }
        assert_eq!(
            problem(&settings, Some("personal"), "Personal", "work"),
            None
        );
    }
}
