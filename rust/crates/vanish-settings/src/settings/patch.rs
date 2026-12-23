//! `applyServerSettingsPatch` (`packages/shared/src/serverSettings.ts`) on the settings JSON.

use serde_json::{Map, Value, json};

use super::shape;

type Object = Map<String, Value>;

/// A member of `value` that is present and not `null`.
fn get<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    value.get(key).filter(|member| !member.is_null())
}

fn object(value: Option<&Value>) -> Object {
    value
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

fn array(value: Option<&Value>) -> Vec<Value> {
    value.and_then(Value::as_array).cloned().unwrap_or_default()
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

fn deep_merge(current: &mut Value, patch: Value) {
    match (current, patch) {
        (Value::Object(current), Value::Object(patch)) => {
            for (key, value) in patch {
                match current.get_mut(&key) {
                    Some(existing) if existing.is_object() && value.is_object() => {
                        deep_merge(existing, value);
                    }
                    _ => {
                        current.insert(key, value);
                    }
                }
            }
        }
        (current, patch) => *current = patch,
    }
}

/// A `null` entry removes; any other replaces the entry whole.
fn merge_entries(current: Option<&Value>, patch: &Value) -> Value {
    let mut next = object(current);
    for (id, entry) in patch.as_object().into_iter().flatten() {
        if entry.is_null() {
            next.shift_remove(id);
        } else {
            next.insert(id.clone(), entry.clone());
        }
    }
    next.into()
}

fn by_host(tokens: Option<&Value>) -> Object {
    object(tokens)
        .into_iter()
        .map(|(host, token)| (host.trim().to_lowercase(), token))
        .collect()
}

fn set_member(list: &mut Value, name: &Value, include: bool) {
    let mut names = array(Some(list));
    let found = names.contains(name);
    if include && !found {
        names.push(name.clone());
    } else if !include {
        names.retain(|entry| entry != name);
    }
    *list = names.into();
}

// Background activity: a profile, and overrides on its preset.

const ACTIVITY_KEYS: [&str; 8] = [
    "automaticGitFetchInterval",
    "providerHealthRefreshInterval",
    "hostPowerMonitorActiveInterval",
    "hostPowerMonitorIdleInterval",
    "pauseWhenHostLocked",
    "pauseWhenHostLowPower",
    "pauseWhenClientLowPower",
    "pauseWhenOnBattery",
];

fn preset(profile: &str) -> Object {
    let values: [Value; 8] = match profile {
        "performance" => [
            15_000.into(),
            60_000.into(),
            30_000.into(),
            120_000.into(),
            true.into(),
            false.into(),
            false.into(),
            false.into(),
        ],
        "battery-saver" => [
            0.into(),
            900_000.into(),
            60_000.into(),
            600_000.into(),
            true.into(),
            true.into(),
            true.into(),
            true.into(),
        ],
        _ => [
            30_000.into(),
            300_000.into(),
            30_000.into(),
            300_000.into(),
            true.into(),
            true.into(),
            true.into(),
            false.into(),
        ],
    };
    ACTIVITY_KEYS
        .into_iter()
        .map(str::to_owned)
        .zip(values)
        .collect()
}

fn base_profile(activity: &Value) -> String {
    let profile = activity["profile"].as_str().unwrap_or("balanced");
    if profile == "custom" {
        activity["baseProfile"]
            .as_str()
            .unwrap_or("balanced")
            .to_owned()
    } else {
        profile.to_owned()
    }
}

/// The base profile and the eight values in force.
fn resolve(activity: &Value) -> (String, Object) {
    let base = base_profile(activity);
    let mut values = preset(&base);
    if activity["profile"] == "custom" {
        for key in ACTIVITY_KEYS {
            if let Some(value) = get(&activity["overrides"], key) {
                values.insert(key.to_owned(), value.clone());
            }
        }
    }
    (base, values)
}

fn normalize_activity(activity: &Value) -> Value {
    if activity["profile"] != "custom" {
        return json!({"schemaVersion": 1, "profile": activity["profile"], "overrides": {}});
    }
    let (base, values) = resolve(activity);
    let preset = preset(&base);
    let overrides: Object = values
        .into_iter()
        .filter(|(key, value)| preset.get(key) != Some(value))
        .collect();
    if overrides.is_empty() {
        json!({"schemaVersion": 1, "profile": base, "overrides": {}})
    } else {
        json!({
            "schemaVersion": 1,
            "profile": "custom",
            "baseProfile": base,
            "overrides": overrides,
        })
    }
}

/// The activity settings, taking the older flat fields into account while they alone are set.
fn server_activity(settings: &Value) -> Value {
    let activity = &settings["backgroundActivity"];
    let is_default = activity["profile"] == "balanced"
        && get(activity, "baseProfile").is_none()
        && object(activity.get("overrides")).is_empty();
    let legacy = text(settings, "backgroundActivityProfile");
    let git = &settings["automaticGitFetchInterval"];
    let health = &settings["providerHealthRefreshInterval"];
    let flat = legacy != "balanced" || *git != json!(30_000) || *health != json!(300_000);
    let (base, values) = if is_default && flat {
        let preset = preset(legacy);
        let mut overrides = Object::new();
        for (key, value) in [
            ("automaticGitFetchInterval", git),
            ("providerHealthRefreshInterval", health),
        ] {
            if preset.get(key) != Some(value) {
                overrides.insert(key.to_owned(), value.clone());
            }
        }
        let profile = if overrides.is_empty() {
            legacy
        } else {
            "custom"
        };
        resolve(&json!({"profile": profile, "baseProfile": legacy, "overrides": overrides}))
    } else {
        resolve(activity)
    };
    normalize_activity(&json!({"profile": "custom", "baseProfile": base, "overrides": values}))
}

/// Turns patches of the older per project maps into patches of the project entries.
fn translate_legacy_overrides(current: &Value, patch: &mut Object) {
    let maps = [
        (
            "projectAgentBrowserAccessOverrides",
            "enableAgentBrowserAccess",
        ),
        ("projectAutoPullOverrides", "defaultAutoPull"),
        ("projectScriptOverrides", "defaultProjectScripts"),
    ]
    .map(|(map, member)| (patch.shift_remove(map), member));
    if maps.iter().all(|(map, _)| map.is_none()) {
        return;
    }
    let mut entries = object(patch.get("projectSettingsOverrides"));
    // Canonical entries outrank the older maps.
    let canonical: Vec<String> = entries.keys().cloned().collect();
    for (map, member) in maps {
        for (project, value) in map
            .as_ref()
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            if canonical.contains(project) {
                continue;
            }
            let mut entry = match entries.get(project) {
                Some(Value::Null) | None => {
                    object(current["projectSettingsOverrides"].get(project))
                }
                entry => object(entry),
            };
            if value.is_null() {
                entry.shift_remove(member);
            } else {
                entry.insert(member.to_owned(), value.clone());
            }
            let entry = if entry.is_empty() {
                Value::Null
            } else {
                entry.into()
            };
            entries.insert(project.clone(), entry);
        }
    }
    patch.insert("projectSettingsOverrides".into(), entries.into());
}

/// Entries are replaced whole, so a client can clear a key. Clients from before provider
/// overrides leave `providerInstances` out; it is kept.
fn merge_project_overrides(current: &Value, patch: &Value) -> Value {
    let mut next = object(Some(current));
    for (project, entry) in patch.as_object().into_iter().flatten() {
        if entry.is_null() {
            next.shift_remove(project);
            continue;
        }
        let mut merged = object(Some(entry));
        if !merged.contains_key("providerInstances")
            && let Some(stored) = current[project].get("providerInstances")
        {
            merged.insert("providerInstances".into(), stored.clone());
        }
        next.insert(project.clone(), merged.into());
    }
    next.retain(|_, entry| entry.as_object().is_none_or(|entry| !entry.is_empty()));
    next.into()
}

/// Sets one server in a project's overrides, or removes it with `None`.
pub(crate) fn set_project_mcp_server(
    settings: &mut Value,
    project: &str,
    name: &str,
    server: Option<Value>,
) {
    let present = settings["projectSettingsOverrides"][project]["mcpServers"]
        .get(name)
        .is_some();
    if server.is_none() && !present {
        return;
    }
    let mut overrides = object(settings.get("projectSettingsOverrides"));
    let mut entry = object(overrides.get(project));
    let mut servers = object(entry.get("mcpServers"));
    servers.shift_remove(name);
    if let Some(server) = server {
        servers.insert(name.to_owned(), server);
    }
    entry.insert("mcpServers".into(), servers.into());
    overrides.insert(project.to_owned(), entry.into());
    settings["projectSettingsOverrides"] = overrides.into();
}

fn model_preferences(preferences: Value, patch: &Object) -> Value {
    let empty = || json!({"hiddenModels": [], "modelOrder": []});
    let mut next = preferences;
    let hidden = array(patch.get("setModelsHidden"));
    if !hidden.is_empty() {
        let mut updated = object(Some(&next));
        for change in hidden {
            let provider = text(&change, "provider");
            let mut preferences = updated.get(provider).cloned().unwrap_or_else(empty);
            let mut models = array(preferences.get("hiddenModels"));
            models.retain(|model| *model != change["model"]);
            if change["hidden"] == true {
                models.push(change["model"].clone());
            }
            preferences["hiddenModels"] = models.into();
            updated.insert(provider.to_owned(), preferences);
        }
        next = updated.into();
    }
    if let Some(order) = patch.get("setProviderModelOrder") {
        let provider = text(order, "provider");
        let mut updated = object(Some(&next));
        let mut preferences = updated.get(provider).cloned().unwrap_or_else(empty);
        preferences["modelOrder"] = order["modelOrder"].clone();
        updated.insert(provider.to_owned(), preferences);
        next = updated.into();
    }
    next
}

fn favorites(current: &Value, patch: &Object) -> Value {
    let migrate = patch.get("migrateModelPreferences");
    let initial = patch
        .get("favorites")
        .filter(|v| !v.is_null())
        .or_else(|| get(current, "favorites"))
        .or_else(|| migrate.and_then(|m| get(m, "favorites")))
        .cloned()
        .unwrap_or(Value::Null);
    let Some(changes) = patch.get("setModelFavorites").and_then(Value::as_array) else {
        return initial;
    };
    let mut favorites = array(Some(&initial));
    for change in changes {
        let matches = |favorite: &Value| {
            favorite["provider"] == change["provider"] && favorite["model"] == change["model"]
        };
        if change["favorite"] != true {
            favorites.retain(|favorite| !matches(favorite));
        } else if !favorites.iter().any(matches) {
            favorites.push(json!({"provider": change["provider"], "model": change["model"]}));
        }
    }
    favorites.into()
}

fn approvals(current: &Value, patch: &Object) -> Vec<Value> {
    let key = |approval: &Value| {
        ["projectId", "instanceId", "server", "tool"].map(|field| approval[field].clone())
    };
    let mut approvals = array(current.get("codexMcpToolApprovals"));
    if let Some(remember) = patch.get("rememberCodexMcpToolApproval")
        && !approvals.iter().any(|a| key(a) == key(remember))
    {
        approvals.push(remember.clone());
    }
    if let Some(revoked) = patch
        .get("revokeCodexMcpToolApprovals")
        .and_then(Value::as_array)
    {
        approvals.retain(|a| !revoked.iter().any(|r| key(a) == key(r)));
    }
    approvals
}

/// A change of the flat activity fields, as a change of `backgroundActivity`.
fn activity_patch(current_activity: &Value, patch: &Object) -> Option<Value> {
    let mut intervals = Object::new();
    for key in ["automaticGitFetchInterval", "providerHealthRefreshInterval"] {
        if let Some(value) = patch.get(key) {
            intervals.insert(key.to_owned(), value.clone());
        }
    }
    if let Some(profile) = patch.get("backgroundActivityProfile") {
        return Some(if intervals.is_empty() {
            json!({"schemaVersion": 1, "profile": profile, "overrides": {}})
        } else {
            json!({
                "schemaVersion": 1,
                "profile": "custom",
                "baseProfile": profile,
                "overrides": intervals,
            })
        });
    }
    if intervals.is_empty() {
        return None;
    }
    let mut overrides = if current_activity["profile"] == "custom" {
        object(current_activity.get("overrides"))
    } else {
        Object::new()
    };
    overrides.extend(intervals);
    Some(json!({
        "schemaVersion": 1,
        "profile": "custom",
        "baseProfile": base_profile(current_activity),
        "overrides": overrides,
    }))
}

fn worktree_cleanup(current: &Value, next: &Value, patch: &Value) -> Value {
    if patch["mode"] != "custom" {
        return patch.clone();
    }
    let mut rules = Object::new();
    for key in [
        "worktreeKeepWhen",
        "worktreeAfterDays",
        "worktreeSettledAfterDays",
        "worktreeOnMerge",
        "worktreeOnDelete",
        "worktreeUnchanged",
    ] {
        rules.insert(key.to_owned(), next["storageCleanup"][key].clone());
    }
    if current["worktreeCleanup"]["mode"] == "custom" {
        rules.extend(object(current["worktreeCleanup"].get("rules")));
    }
    rules.extend(object(patch.get("rules")));
    json!({"mode": "custom", "rules": rules})
}

fn text_generation(current: &Value, patch: &Value) -> Value {
    let selection = &current["textGenerationModelSelection"];
    let pick = |key| get(patch, key).unwrap_or(&selection[key]).clone();
    let options = if get(patch, "instanceId").is_some() || get(patch, "model").is_some() {
        array(patch.get("options"))
    } else {
        match patch.get("options").and_then(Value::as_array) {
            None => array(selection.get("options")),
            Some(changes) if changes.is_empty() => Vec::new(),
            Some(changes) => {
                let mut merged = array(selection.get("options"));
                for change in changes {
                    match merged.iter_mut().find(|o| o["id"] == change["id"]) {
                        Some(option) => option["value"] = change["value"].clone(),
                        None => merged.push(change.clone()),
                    }
                }
                merged
            }
        }
    };
    let mut next = json!({"instanceId": pick("instanceId"), "model": pick("model")});
    if !options.is_empty() {
        next["options"] = options.into();
    }
    next
}

fn source_control_hosts(current: &Value, patch: &Value) -> Value {
    let mut next = object(current.get("sourceControlHosts"));
    for (kind, fields) in patch.as_object().into_iter().flatten() {
        let saved = next.get(kind).cloned().unwrap_or_else(|| json!({}));
        let mut host = object(Some(&saved));
        host.extend(object(Some(fields)));
        // Older clients send the whole token map; a host missing from it keeps its token. An
        // empty map still clears them all.
        if fields["tokens"].as_object().is_some_and(|t| !t.is_empty()) {
            let mut tokens = by_host(saved.get("tokens"));
            tokens.extend(by_host(fields.get("tokens")));
            host.insert("tokens".into(), tokens.into());
        }
        next.insert(kind.clone(), host.into());
    }
    next.into()
}

/// `current` (the whole settings) with `patch` applied.
#[must_use]
pub fn apply(current: &Value, patch: &Value) -> Value {
    let mut patch = object(Some(patch));
    translate_legacy_overrides(current, &mut patch);
    let codex_approvals = approvals(current, &patch);
    let current_activity = server_activity(current);
    let derived_activity = activity_patch(&current_activity, &patch);
    let favorites = favorites(current, &patch);
    let preferences = patch
        .get("providerModelPreferences")
        .filter(|v| !v.is_null())
        .or_else(|| get(current, "providerModelPreferences"))
        .or_else(|| {
            patch
                .get("migrateModelPreferences")
                .and_then(|m| get(m, "providerModelPreferences"))
        })
        .cloned()
        .unwrap_or(Value::Null);
    let preferences = model_preferences(preferences, &patch);

    let selection = patch.get("textGenerationModelSelection").cloned();
    let off = patch.get("setAgentMcpServerOff").cloned();
    let eager = patch.get("setMcpServerEager").cloned();
    let removed_server = patch.get("removeProjectMcpServer").cloned();
    let legacy_compaction = patch.get("compactIdleThreads").cloned();
    let compaction = patch.get("idleCompaction").cloned();

    // Everything not listed here merges member by member.
    let special: Object = [
        "migrateModelPreferences",
        "setModelFavorites",
        "setModelsHidden",
        "setProviderModelOrder",
        "providerModelPreferences",
        "automaticGitFetchInterval",
        "providerHealthRefreshInterval",
        "backgroundActivityProfile",
        "backgroundActivity",
        "worktreeCleanup",
        "usageLimitSources",
        "textGenerators",
        "secretProviders",
        "sourceControlHosts",
        "usagePriceOverrides",
        "usageModelAliases",
        "mcpServers",
        "removeProjectMcpServer",
        "rememberCodexMcpToolApproval",
        "revokeCodexMcpToolApprovals",
        "setAgentMcpServerOff",
        "setMcpServerEager",
        "projectSettingsOverrides",
    ]
    .into_iter()
    .filter_map(|key| Some((key.to_owned(), patch.shift_remove(key)?)))
    .collect();

    let mut next = current.clone();
    deep_merge(&mut next, patch.clone().into());

    if let Some(change) = off {
        set_member(
            &mut next["disabledAgentMcpServers"],
            &change["name"],
            change["off"] == true,
        );
    }
    if let Some(change) = eager {
        set_member(
            &mut next["eagerMcpServers"],
            &change["name"],
            change["eager"] == true,
        );
    }
    next["favorites"] = favorites;
    next["providerModelPreferences"] = preferences;
    if let Some(cleanup) = special.get("worktreeCleanup") {
        next["worktreeCleanup"] = worktree_cleanup(current, &next, cleanup);
    }
    next["backgroundActivity"] = match (special.get("backgroundActivity"), derived_activity) {
        (Some(change), _) => {
            let mut merged = current_activity.clone();
            deep_merge(&mut merged, change.clone());
            if let Some(overrides) = change.get("overrides") {
                merged["overrides"] = overrides.clone();
            }
            merged
        }
        (None, Some(derived)) => derived,
        (None, None) => current_activity,
    };
    // These replace rather than merge: a set layout or selection is the whole value.
    for key in [
        "providerInstances",
        "defaultSidebarRowLayout",
        "defaultModelSelection",
        "fallbackModelSelection",
        "defaultProjectScripts",
        "disabledSkills",
        "sourceControlWriterModelSelection",
        "reviewGuideModelSelection",
    ] {
        if let Some(value) = patch.get(key) {
            next[key] = value.clone();
        }
    }
    if let Some(directory) = patch.get("worktreesDirectory")
        && *directory != current["worktreesDirectory"]
    {
        let mut previous = array(current.get("previousWorktreesDirectories"));
        let old = &current["worktreesDirectory"];
        let remember = *old != "" && !previous.contains(old);
        previous.retain(|entry| entry != directory);
        if remember {
            previous.push(old.clone());
        }
        next["previousWorktreesDirectories"] = previous.into();
    }
    if let Some(hosts) = special.get("sourceControlHosts") {
        next["sourceControlHosts"] = source_control_hosts(current, hosts);
    }
    if let Some(projects) = special.get("projectSettingsOverrides") {
        next["projectSettingsOverrides"] =
            merge_project_overrides(&current["projectSettingsOverrides"], projects);
    }
    for key in [
        "usageLimitSources",
        "secretProviders",
        "usagePriceOverrides",
        "usageModelAliases",
        "mcpServers",
    ] {
        if let Some(entries) = special.get(key) {
            next[key] = merge_entries(current.get(key), entries);
        }
    }
    if let Some(generators) = special.get("textGenerators") {
        // An update changes only a generator that still exists.
        let entries: Object = object(Some(generators))
            .into_iter()
            .filter_map(|(id, entry)| match entry.get("update") {
                Some(update) => current["textGenerators"]
                    .get(&id)
                    .is_some()
                    .then(|| (id, update.clone())),
                None => Some((id, entry)),
            })
            .collect();
        next["textGenerators"] = merge_entries(current.get("textGenerators"), &entries.into());
    }

    let normalized = normalize_activity(&next["backgroundActivity"]);
    let (profile, values) = resolve(&normalized);
    let mode = match (compaction, legacy_compaction) {
        (Some(mode), _) => mode,
        (None, Some(Value::String(mode))) => mode.into(),
        (None, Some(Value::Bool(true))) => "beforeCacheExpires".into(),
        (None, Some(_)) => {
            if shape::global_idle_compaction(current) == "off" {
                "off".into()
            } else {
                "onReturn".into()
            }
        }
        (None, None) => shape::global_idle_compaction(current),
    };
    shape::set_idle_compaction(&mut next, mode);
    next["codexMcpToolApprovals"] = codex_approvals.into();
    shape::derive_legacy_overrides(&mut next);
    next["backgroundActivity"] = normalized;
    for key in ["automaticGitFetchInterval", "providerHealthRefreshInterval"] {
        next[key] = values.get(key).cloned().unwrap_or_default();
    }
    next["backgroundActivityProfile"] = profile.into();
    if let Some(removed) = removed_server {
        set_project_mcp_server(
            &mut next,
            text(&removed, "projectId"),
            text(&removed, "name"),
            None,
        );
    }
    if let Some(selection) = selection {
        next["textGenerationModelSelection"] = text_generation(current, &selection);
    }
    next
}
