//! Settings sent without their defaults, for a client that has the same defaults.

use std::sync::LazyLock;

use indexmap::IndexMap;
use serde_json::{Map, Value};

use crate::{ServerSettings, ServerSettingsWirePatch, canonical_json_digest, wire::Wire};

type Object = Map<String, Value>;

/// Settings whose members are compared with their default one by one.
const NESTED_KEYS: [&str; 3] = [
    "observability",
    "sourceControlWritingStyle",
    "storageCleanup",
];

/// Older maps that repeat what `projectSettingsOverrides` holds, with the member they repeat.
const LEGACY_PROJECT_OVERRIDES: [(&str, &str); 3] = [
    (
        "projectAgentBrowserAccessOverrides",
        "enableAgentBrowserAccess",
    ),
    ("projectAutoPullOverrides", "defaultAutoPull"),
    ("projectScriptOverrides", "defaultProjectScripts"),
];

const SPARSE_TAG: &str = "SparseServerSettings";

/// The defaults as they are written. A failure here fails every use and is caught by the tests.
static DEFAULTS: LazyLock<Object> =
    LazyLock::new(|| match serde_json::to_value(ServerSettings::default()) {
        Ok(Value::Object(defaults)) => defaults,
        _ => Object::new(),
    });

/// What a client sends to say which defaults it has.
#[must_use]
pub fn server_settings_defaults_digest() -> &'static str {
    static DIGEST: LazyLock<String> = LazyLock::new(|| {
        let legacy: Vec<&str> = LEGACY_PROJECT_OVERRIDES
            .iter()
            .map(|(key, _)| *key)
            .collect();
        canonical_json_digest(&serde_json::json!({
            "defaults": Value::Object(DEFAULTS.clone()),
            "nested": NESTED_KEYS,
            "legacy": legacy,
        }))
    });
    &DIGEST
}

/// The older project maps as `projectSettingsOverrides` implies them.
fn legacy_project_overrides(overrides: Option<&Value>) -> [(&'static str, Object); 3] {
    LEGACY_PROJECT_OVERRIDES.map(|(key, member)| {
        let derived = overrides
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter_map(|(project, entry)| Some((project.clone(), entry.get(member)?.clone())))
            .collect();
        (key, derived)
    })
}

fn strip(encoded: Object) -> Object {
    let derived = legacy_project_overrides(encoded.get("projectSettingsOverrides"));
    let mut sparse = Object::new();
    for (key, value) in encoded {
        if let Some((_, implied)) = derived.iter().find(|(name, _)| *name == key) {
            if value.as_object() != Some(implied) {
                sparse.insert(key, value);
            }
            continue;
        }
        let default = DEFAULTS.get(&key);
        match (value, default) {
            (Value::Object(mut members), Some(Value::Object(defaults)))
                if NESTED_KEYS.contains(&key.as_str()) =>
            {
                members.retain(|name, member| defaults.get(name) != Some(member));
                if !members.is_empty() {
                    sparse.insert(key, members.into());
                }
            }
            (value, default) => {
                if default != Some(&value) {
                    sparse.insert(key, value);
                }
            }
        }
    }
    sparse
}

fn hydrate(sparse: Object) -> Object {
    let derived = legacy_project_overrides(sparse.get("projectSettingsOverrides"));
    let mut hydrated = sparse;
    // Sparse replies decode through a shape where this missing key means an old server.
    if !hydrated.contains_key("promptSuggestionsEnabled")
        && let Some(value) = DEFAULTS.get("promptSuggestionsEnabled")
    {
        hydrated.insert("promptSuggestionsEnabled".to_owned(), value.clone());
    }
    for (key, implied) in derived {
        if !hydrated.contains_key(key) && !implied.is_empty() {
            hydrated.insert(key.to_owned(), implied.into());
        }
    }
    hydrated
}

impl ServerSettings {
    /// The settings that differ from the defaults.
    ///
    /// # Errors
    /// When the settings cannot be written as JSON.
    pub fn to_sparse(&self) -> Result<IndexMap<String, Value>, serde_json::Error> {
        Ok(match serde_json::to_value(self)? {
            Value::Object(encoded) => strip(encoded).into_iter().collect(),
            _ => IndexMap::new(),
        })
    }

    /// The settings that `sparse` stands for.
    ///
    /// # Errors
    /// When a setting in `sparse` is not valid.
    pub fn from_sparse(sparse: IndexMap<String, Value>) -> Result<Self, serde_json::Error> {
        serde_json::from_value(hydrate(sparse.into_iter().collect()).into())
    }
}

impl ServerSettingsWirePatch {
    /// The change from `previous` to `next`.
    ///
    /// # Errors
    /// When either side cannot be written as JSON.
    pub fn between(
        previous: &ServerSettings,
        next: &ServerSettings,
    ) -> Result<Self, serde_json::Error> {
        let previous = previous.to_sparse()?;
        let next = next.to_sparse()?;
        let reset: Vec<String> = previous
            .keys()
            .filter(|key| !next.contains_key(*key))
            .cloned()
            .collect();
        let set = next
            .into_iter()
            .filter(|(key, value)| previous.get(key) != Some(value))
            .collect();
        Ok(Self {
            set,
            reset: (!reset.is_empty()).then_some(reset),
        })
    }
}

/// The reply to `server.updateSettings`, sparse when `sparseWire` is set.
pub(crate) const UPDATE_RESULT: Wire = Wire {
    expand: |value| {
        if value.get("_tag").and_then(Value::as_str) != Some(SPARSE_TAG) {
            return;
        }
        if let Some(Value::Object(sparse)) = value.get_mut("settings").map(Value::take) {
            *value = hydrate(sparse).into();
        }
    },
    compact: |value| match value {
        Value::Object(mut encoded) if encoded.get("sparseWire") == Some(&Value::Bool(true)) => {
            encoded.shift_remove("sparseWire");
            serde_json::json!({ "_tag": SPARSE_TAG, "settings": Value::Object(strip(encoded)) })
        }
        other => other,
    },
};
