//! What the server does to settings between the file and memory: hand written shapes, the
//! normal form, the sparse form written back, and the text generation fallback.

use serde_json::{Map, Value, json};

type Object = Map<String, Value>;

fn entries(value: &mut Value) -> impl Iterator<Item = (&String, &mut Value)> {
    value.as_object_mut().into_iter().flatten()
}

fn pairs(values: &Value, sensitive: bool) -> Value {
    match values.as_object() {
        Some(values) => values
            .iter()
            .map(|(name, value)| {
                let mut pair = json!({"name": name, "value": value});
                if sensitive {
                    pair["sensitive"] = true.into();
                }
                pair
            })
            .collect(),
        None => values.clone(),
    }
}

/// An MCP server written as other agents' configs and server docs write one.
fn read_mcp_snippet(entry: &mut Value) {
    let Some(snippet) = entry.as_object() else {
        return;
    };
    if snippet.contains_key("transport") {
        return;
    }
    let transport = if let Some(command) = snippet.get("command").filter(|c| c.is_string()) {
        let mut transport = json!({"type": "stdio", "command": command});
        if let Some(args) = snippet.get("args") {
            transport["args"] = args.clone();
        }
        if let Some(env) = snippet.get("env") {
            transport["env"] = pairs(env, false);
        }
        transport
    } else {
        let url = match snippet.get("url") {
            Some(url) if url.is_string() => Some(url),
            _ => snippet.get("serverUrl").filter(|url| url.is_string()),
        };
        let Some(url) = url else {
            return;
        };
        let mut transport = json!({"type": "http", "url": url});
        if let Some(headers) = snippet.get("headers") {
            // Often a login.
            transport["headers"] = pairs(headers, true);
        }
        if let Some(oauth) = snippet.get("oauth") {
            let mut oauth = oauth.clone();
            if let Some(secret) = oauth.get("clientSecret").filter(|s| s.is_string()).cloned() {
                oauth["clientSecret"] = json!({"value": secret, "sensitive": true});
            }
            transport["oauth"] = oauth;
        }
        transport
    };
    let mut server = json!({"transport": transport});
    if let Some(enabled) = snippet.get("enabled") {
        server["enabled"] = enabled.clone();
    } else if snippet.get("disabled") == Some(&Value::Bool(true)) {
        server["enabled"] = false.into();
    }
    *entry = server;
}

/// Older files name values of a password manager, which Vanish no longer reads: they count as not
/// set.
fn without_references(value: &mut Value) {
    if value["provider"].is_string() && value["reference"].is_string() {
        *value = "".into();
        return;
    }
    match value {
        Value::Object(members) => members.values_mut().for_each(without_references),
        Value::Array(members) => members.iter_mut().for_each(without_references),
        _ => {}
    }
}

/// Rewrites what a person may type into the shapes the contracts read.
pub(crate) fn read_hand_written(file: &mut Value) {
    without_references(file);
    if let Some(servers) = file.get_mut("mcpServers") {
        for (_, server) in entries(servers) {
            read_mcp_snippet(server);
        }
    }
    if let Some(projects) = file.get_mut("projectSettingsOverrides") {
        for (_, overrides) in entries(projects) {
            if let Some(servers) = overrides.get_mut("mcpServers") {
                for (_, server) in entries(servers) {
                    read_mcp_snippet(server);
                }
            }
        }
    }
    if let Some(instances) = file.get_mut("providerInstances") {
        for (_, instance) in entries(instances) {
            let Some(instance) = instance.as_object_mut() else {
                continue;
            };
            let Some(binary) = instance.get("binaryPath").filter(|p| p.is_string()) else {
                continue;
            };
            let mut config = instance
                .get("config")
                .filter(|config| !config.is_null())
                .cloned()
                .unwrap_or_else(|| json!({}));
            if !config.is_object() || config.get("binaryPath").is_some() {
                continue;
            }
            config["binaryPath"] = binary.clone();
            instance.remove("binaryPath");
            instance.insert("config".into(), config);
        }
    }
}

pub(crate) fn global_idle_compaction(settings: &Value) -> Value {
    if let Some(mode) = settings
        .get("idleCompaction")
        .filter(|mode| !mode.is_null())
    {
        return mode.clone();
    }
    match settings.get("compactIdleThreads") {
        Some(Value::String(mode)) => mode.clone().into(),
        Some(Value::Bool(true)) => "beforeCacheExpires".into(),
        _ => "onReturn".into(),
    }
}

pub(crate) fn set_idle_compaction(settings: &mut Value, mode: Value) {
    settings["compactIdleThreads"] = (mode == "beforeCacheExpires").into();
    settings["idleCompaction"] = mode;
}

/// The older per project maps, as `projectSettingsOverrides` implies them.
pub(crate) fn derive_legacy_overrides(settings: &mut Value) {
    for (map, member) in [
        (
            "projectAgentBrowserAccessOverrides",
            "enableAgentBrowserAccess",
        ),
        ("projectAutoPullOverrides", "defaultAutoPull"),
        ("projectScriptOverrides", "defaultProjectScripts"),
    ] {
        let derived: Object = settings
            .get("projectSettingsOverrides")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter_map(|(project, entry)| Some((project.clone(), entry.get(member)?.clone())))
            .collect();
        settings[map] = derived.into();
    }
}

/// `config.enabled` moves beside `driver`; a `false` in either place wins.
fn normalize_instances(settings: &mut Value) {
    let Some(instances) = settings.get_mut("providerInstances") else {
        return;
    };
    for (_, instance) in entries(instances) {
        let Some(flag) = instance["config"]["enabled"].as_bool() else {
            continue;
        };
        let outer = instance.get("enabled").and_then(Value::as_bool);
        instance["enabled"] = (flag && outer != Some(false) && outer.unwrap_or(flag)).into();
        if let Some(config) = instance["config"].as_object_mut() {
            config.remove("enabled");
        }
    }
}

pub(crate) fn normalize(settings: &mut Value) {
    normalize_instances(settings);
    let mode = global_idle_compaction(settings);
    set_idle_compaction(settings, mode);
    derive_legacy_overrides(settings);
}

/// Settings whose value is written whole, never member by member.
const ATOMIC_KEYS: [&str; 6] = [
    "backgroundActivity",
    "automaticGitFetchInterval",
    "providerHealthRefreshInterval",
    "sourceControlWriterModelSelection",
    "textGenerationModelSelection",
    "fallbackModelSelection",
];

/// What of `current` differs from `defaults`; this is all the file holds.
pub(crate) fn strip_defaults(current: &Value, defaults: &Value) -> Value {
    fn strip(current: &Value, defaults: Option<&Value>, atomic: &[&str]) -> Option<Value> {
        match (current, defaults) {
            (Value::Object(current), Some(Value::Object(defaults))) => {
                let next: Object = current
                    .iter()
                    .filter_map(|(key, value)| {
                        let default = defaults.get(key);
                        let value = if atomic.contains(&key.as_str()) {
                            (default != Some(value)).then(|| value.clone())
                        } else {
                            strip(value, default, atomic)
                        };
                        Some((key.clone(), value?))
                    })
                    .collect();
                (!next.is_empty()).then(|| next.into())
            }
            (current, defaults) => (defaults != Some(current)).then(|| current.clone()),
        }
    }
    // Settings that are empty by default hold one whole value.
    let atomic: Vec<&str> = ATOMIC_KEYS
        .into_iter()
        .chain(
            defaults
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(_, value)| value.is_null())
                .map(|(key, _)| key.as_str()),
        )
        .collect();
    strip(current, Some(defaults), &atomic).unwrap_or_else(|| json!({}))
}

/// The file may hold choices that cannot be read, so opt-in behaviour stays off.
pub(crate) fn turn_off_opt_ins(defaults: &mut Value) {
    for key in [
        "continueThreadsAfterServerUpdate",
        "deleteOldToolCalls",
        "enableAgentBrowserAccess",
        "sidebarAutoSettleOnMerge",
        "promptSuggestionsEnabled",
    ] {
        defaults[key] = false.into();
    }
    defaults["usageHistoryRetentionDays"] = "unlimited".into();
    defaults["defaultRuntimeMode"] = "approval-required".into();
    defaults["sidebarAutoSettleAfterDays"] = Value::Null;
}

const TEXT_DRIVERS: [(&str, &str, &str); 3] = [
    // Driver, its text generation model, and the model its thread default falls back on.
    ("codex", "gpt-6-luna", "gpt-6-luna"),
    ("claudeAgent", "claude-haiku-5-5", "claude-haiku-5-5"),
    ("antigravity", "antigravity-default", "antigravity-default"),
];

fn instance_enabled(driver: &str, instance: Option<&Value>) -> bool {
    let outer = instance
        .and_then(|i| i.get("enabled"))
        .and_then(Value::as_bool);
    let inner = instance.and_then(|i| i["config"]["enabled"].as_bool());
    if outer == Some(false) || inner == Some(false) {
        return false;
    }
    outer.or(inner).unwrap_or(driver != "antigravity")
}

fn selection_enabled(settings: &Value, id: &str) -> bool {
    if let Some(enabled) = settings["textGenerators"][id]["enabled"].as_bool() {
        return enabled;
    }
    match settings["providerInstances"].get(id) {
        Some(instance) => instance_enabled(
            instance["driver"].as_str().unwrap_or_default(),
            Some(instance),
        ),
        None => matches!(id, "codex" | "claudeAgent"),
    }
}

fn custom_model(instance: Option<&Value>, slug: &str) -> bool {
    instance
        .and_then(|instance| instance["config"]["customModels"].as_array())
        .is_some_and(|models| {
            models.iter().any(|model| {
                model
                    .as_str()
                    .or_else(|| model["slug"].as_str())
                    .is_some_and(|model| model.trim() == slug)
            })
        })
}

/// Picks another text generation model while the chosen one's provider is off.
pub(crate) fn resolve_text_generation(settings: &mut Value) {
    let chosen = settings["textGenerationModelSelection"]["instanceId"]
        .as_str()
        .unwrap_or_default();
    if selection_enabled(settings, chosen) {
        return;
    }
    let instances = &settings["providerInstances"];
    let thread_default = &settings["defaultModelSelection"];
    let defaults = TEXT_DRIVERS.iter().map(|(driver, ..)| (*driver, *driver));
    let configured = instances
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(id, instance)| Some((id.as_str(), instance["driver"].as_str()?)));
    let fallback = defaults.chain(configured).find_map(|(id, driver)| {
        let (_, model, _) = TEXT_DRIVERS.iter().find(|(d, ..)| *d == driver)?;
        let instance = instances.get(id);
        if instance.is_some_and(|instance| instance["driver"] != driver) {
            return None;
        }
        if !instance_enabled(driver, instance) {
            return None;
        }
        let custom = thread_default["instanceId"] == id
            && thread_default["model"]
                .as_str()
                .is_some_and(|slug| custom_model(instance, slug));
        Some(if custom {
            thread_default.clone()
        } else {
            json!({"instanceId": id, "model": model})
        })
    });
    if let Some(fallback) = fallback {
        settings["textGenerationModelSelection"] = fallback;
    }
}
