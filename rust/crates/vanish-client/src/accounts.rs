//! The accounts of the agents as the settings pages show them, and what each change the user makes
//! to one means for the server's settings.
//!
//! A saved secret is never part of what is shown. Saving an account sends the secrets the user left
//! alone as the server gave them, a mark in place of the value, and the server keeps what it has.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};
use vanish_contracts::{
    ClientServerSettingsPatch, ClientServerSettingsPatchSetModelFavoritesItem,
    ClientServerSettingsPatchSetModelsHiddenItem, ClientServerSettingsPatchSetProviderModelOrder,
    CustomModelEntry, CustomModelSetting, EnvironmentValue, ModelCapabilities, ModelSelection,
    ProviderDriverKind, ProviderInstanceConfig, ProviderInstanceEnvironmentVariable,
    ProviderInstanceId, ProviderInstanceMutation, ProviderInstanceMutationMember0,
    ProviderInstanceMutationMember1, ProviderInstanceMutationMember2, ProviderOptionDescriptor,
    ProviderUsageAccess, SelectProviderOptionDescriptorRole, ServerProvider,
    ServerProviderCompatibilityStatus as Compatibility, ServerProviderState,
    ServerProviderUpdateInput, ServerProviderUpdateStatus as Updating,
    ServerProviderVersionAdvisoryStatus as Advisory, ServerUpdateSettingsInput, lit,
};

use crate::ServerConfig;

#[cfg(test)]
mod tests;

/// Stands for a saved secret among the settings of a program.
pub const SAVED: &str = "saved";

const MAX_ID: usize = 64;
const MAX_SLUG: usize = 48;

/// Models that stand for the program's own choice, so nothing can be said about their reasoning.
const ALIASES: &[&str] = &["default", "auto"];
const REASONING: &[&str] = &[
    "reasoningEffort",
    "effort",
    "reasoning",
    "variant",
    "reasoning_effort",
    "thinking_level",
    "thought_level",
    "thinking",
];

/// npm can install a launcher without its platform package; the launcher then says this.
const MISSING_FILES: &str = "Missing optional dependency";

/// A vendor's program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Agent {
    Claude,
    Codex,
    Antigravity,
}

impl Agent {
    #[must_use]
    pub fn of(driver: &ProviderDriverKind) -> Option<Self> {
        [Self::Claude, Self::Codex, Self::Antigravity]
            .into_iter()
            .find(|agent| agent.driver() == driver.as_str())
    }

    #[must_use]
    pub const fn driver(self) -> &'static str {
        match self {
            Self::Claude => "claudeAgent",
            Self::Codex => "codex",
            Self::Antigravity => "antigravity",
        }
    }

    /// The setting that names an account's folder, and where the folders of added accounts lie.
    /// Without one an added account would share the sign-in of the vendor's own folder.
    const fn folders(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::Claude => Some(("homePath", "~/.claude-accounts")),
            Self::Codex => Some(("shadowHomePath", "~/.codex-accounts")),
            // The server gives each of its accounts a folder.
            Self::Antigravity => None,
        }
    }
}

/// Why a change cannot be made, in words for the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AccountError {
    #[error("This account is not there any more.")]
    Gone,
    #[error("This account has no model yet. Sign in first.")]
    NoModel,
    #[error("This model is not there any more.")]
    ModelGone,
    #[error("This model is in the list already.")]
    ModelExists,
    #[error("There is no newer version to install.")]
    NoUpdate,
    #[error("The account could not be named. Try another name.")]
    Name,
}

/// One variable an account's program is started with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variable {
    pub name: String,
    /// Empty for a saved sensitive one.
    pub value: String,
    pub sensitive: bool,
}

/// One model an account offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Model {
    pub slug: String,
    pub name: String,
    /// Added by the user.
    pub is_custom: bool,
    /// Not offered in the picker.
    pub hidden: bool,
    pub favorite: bool,
    /// The model whose choices one of the user's own offers.
    pub options_from: Option<String>,
    /// What sets it apart.
    pub notes: Vec<&'static str>,
}

/// What the user changes about an account. What is not given stays.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Change {
    pub name: Option<String>,
    /// `Some(None)` takes the color away.
    pub color: Option<Option<String>>,
    pub enabled: Option<bool>,
    pub usage_access: Option<bool>,
    /// All of them. A sensitive one without a value keeps what is saved.
    pub environment: Option<Vec<Variable>>,
    /// All of them. A setting that is left out goes back to its default.
    pub settings: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelChange {
    Hide {
        slugs: Vec<String>,
        hidden: bool,
    },
    Favorite {
        slug: String,
        favorite: bool,
    },
    /// One place up or down among the favorites, the shown or the hidden ones.
    Move {
        slug: String,
        down: bool,
    },
    Add {
        slug: String,
    },
    Edit {
        slug: String,
        name: String,
        options_from: Option<String>,
    },
    Remove {
        slug: String,
    },
}

/// How an update of the program is going.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateStage {
    Idle,
    Running,
    Failed,
}

/// A version to go to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Update {
    /// None when only a range is known, or nothing.
    pub version: Option<String>,
    /// Vanish can do it.
    pub can_update: bool,
    /// What does it by hand.
    pub command: Option<String>,
    /// The present version does not work.
    pub required: bool,
    pub stage: UpdateStage,
    pub message: Option<String>,
    /// Not simply the newest one.
    target: Option<String>,
}

fn provider<'a>(config: &'a ServerConfig, id: &str) -> Option<&'a ServerProvider> {
    config
        .providers
        .iter()
        .find(|found| found.instance_id.as_str() == id)
}

fn saved<'a>(config: &'a ServerConfig, id: &str) -> Option<&'a ProviderInstanceConfig> {
    let instances = &config.settings.provider_instances;
    instances
        .iter()
        .find_map(|(known, held)| (known.as_str() == id).then_some(held))
}

/// The account as the settings hold it, to be sent back with a change.
fn held(
    config: &ServerConfig,
    id: &str,
) -> Result<(ProviderInstanceId, ProviderInstanceConfig), AccountError> {
    let instances = &config.settings.provider_instances;
    if let Some((id, held)) = instances.iter().find(|(known, _)| known.as_str() == id) {
        return Ok((id.clone(), held.clone()));
    }
    // A vendor's first account has no entry until something about it changes.
    let found = provider(config, id).ok_or(AccountError::Gone)?;
    Ok((found.instance_id.clone(), blank(found.driver.clone())))
}

const fn blank(driver: ProviderDriverKind) -> ProviderInstanceConfig {
    ProviderInstanceConfig {
        driver,
        display_name: None,
        accent_color: None,
        environment: None,
        enabled: None,
        usage_access: None,
        config: None,
    }
}

const fn request(
    patch: ClientServerSettingsPatch,
    mutation: Option<ProviderInstanceMutation>,
) -> ServerUpdateSettingsInput {
    ServerUpdateSettingsInput {
        patch,
        provider_instance_mutation: mutation,
        sparse_result: None,
        settings_defaults_digest: None,
    }
}

fn upsert(id: ProviderInstanceId, instance: ProviderInstanceConfig) -> ProviderInstanceMutation {
    ProviderInstanceMutation::Member1(ProviderInstanceMutationMember1 {
        operation: lit::Upsert,
        instance_id: id,
        instance,
    })
}

/// The vendor's first account: it can be reset and not removed.
#[must_use]
pub fn is_built_in(found: &ServerProvider) -> bool {
    found.instance_id.as_str() == found.driver.as_str()
}

/// Something about the account differs from how it came.
#[must_use]
pub fn is_changed(config: &ServerConfig, id: &str) -> bool {
    saved(config, id).is_some()
}

/// The projects that do without this account.
#[must_use]
pub fn off_in(config: &ServerConfig, id: &str) -> Vec<String> {
    let all = config.settings.project_settings_overrides.iter();
    all.filter(|(_, own)| {
        let accounts = own.provider_instances.iter().flatten();
        let mut held = accounts.filter(|(known, _)| known.as_str() == id);
        held.any(|(_, own)| own.enabled == Some(false))
    })
    .map(|(project, _)| project.as_str().to_owned())
    .collect()
}

/// The first check of its program is still to come.
#[must_use]
pub fn is_unchecked(found: &ServerProvider) -> bool {
    found.enabled
        && !found.installed
        && found.status == ServerProviderState::Warning
        && found.availability.is_none()
}

#[must_use]
pub fn may_read_usage(config: &ServerConfig, id: &str) -> bool {
    saved(config, id).and_then(|held| held.usage_access.as_ref())
        != Some(&ProviderUsageAccess::Denied)
}

/// The variables, without the values of the sensitive ones.
#[must_use]
pub fn environment(config: &ServerConfig, id: &str) -> Vec<Variable> {
    let held = saved(config, id).and_then(|held| held.environment.as_deref());
    held.unwrap_or_default()
        .iter()
        .map(|variable| Variable {
            name: variable.name.clone(),
            value: match &variable.value {
                EnvironmentValue::Text(text) if !variable.sensitive => text.clone(),
                _ => String::new(),
            },
            sensitive: variable.sensitive,
        })
        .collect()
}

fn is_secret(key: &str, value: &Value) -> bool {
    key == "apiKey" || value.is_object()
}

fn shown(entries: &Map<String, Value>) -> BTreeMap<String, String> {
    entries
        .iter()
        .filter_map(|(key, value)| {
            let text = match value {
                value if is_secret(key, value) => {
                    (value.as_str() != Some("")).then(|| SAVED.to_owned())
                }
                // How the account was made is not the user's to change.
                Value::String(text) if key != "setupMode" => Some(text.clone()),
                _ => None,
            };
            Some((key.clone(), text?))
        })
        .collect()
}

/// The settings of the account's program; a saved secret is only [`SAVED`].
#[must_use]
pub fn settings(config: &ServerConfig, id: &str) -> BTreeMap<String, String> {
    match saved(config, id).and_then(|held| held.config.as_ref()) {
        Some(Value::Object(entries)) => shown(entries),
        _ => BTreeMap::new(),
    }
}

/// The name of the model new chats start with, when they start with this account.
#[must_use]
pub fn default_model(config: &ServerConfig, id: &str) -> Option<String> {
    let chosen = config.settings.default_model_selection.as_ref()?;
    if chosen.instance_id.as_str() != id {
        return None;
    }
    let models = provider(config, id).map(|found| models(config, found));
    let known = models.and_then(|models| models.into_iter().find(|m| m.slug == chosen.model));
    Some(known.map_or_else(|| chosen.model.clone(), |model| model.name))
}

// ── Models ───────────────────────────────────────────────────────────────────────────────────

struct Known<'a> {
    slug: String,
    name: String,
    is_custom: bool,
    capabilities: Option<&'a ModelCapabilities>,
}

fn own_models(held: Option<&ProviderInstanceConfig>) -> Vec<CustomModelEntry> {
    let list = held
        .and_then(|held| held.config.as_ref()?.get("customModels")?.as_array())
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut entries: Vec<CustomModelEntry> = Vec::new();
    for value in list {
        let entry = match serde_json::from_value(value.clone()) {
            Ok(CustomModelSetting::Text(slug)) => CustomModelEntry {
                slug: slug.trim().to_owned(),
                name: None,
                capabilities: None,
            },
            Ok(CustomModelSetting::CustomModelEntry(entry)) => entry,
            Err(_) => continue,
        };
        if !entry.slug.is_empty() && entries.iter().all(|known| known.slug != entry.slug) {
            entries.push(entry);
        }
    }
    entries
}

fn descriptors(capabilities: Option<&ModelCapabilities>) -> &[ProviderOptionDescriptor] {
    capabilities
        .and_then(|capabilities| capabilities.option_descriptors.as_deref())
        .unwrap_or_default()
}

fn has_fast_mode(capabilities: Option<&ModelCapabilities>) -> bool {
    descriptors(capabilities).iter().any(|option| match option {
        ProviderOptionDescriptor::Boolean(option) => option.id == "fastMode",
        ProviderOptionDescriptor::Select(option) => {
            option.id == "fastMode"
                || (option.id == "serviceTier"
                    && option
                        .options
                        .iter()
                        .any(|choice| choice.id == "fast" || choice.label == "Fast"))
        }
    })
}

fn has_reasoning(capabilities: Option<&ModelCapabilities>) -> bool {
    descriptors(capabilities).iter().any(|option| match option {
        ProviderOptionDescriptor::Boolean(option) => REASONING.contains(&option.id.as_str()),
        ProviderOptionDescriptor::Select(option) => {
            option.role == Some(SelectProviderOptionDescriptorRole::Reasoning)
                || REASONING.contains(&option.id.as_str())
        }
    })
}

/// Every model of an account in the order it is shown: favorites, shown, hidden.
#[must_use]
pub fn models(config: &ServerConfig, found: &ServerProvider) -> Vec<Model> {
    let id = &found.instance_id;
    let own = own_models(saved(config, id.as_str()));
    let preferences = config
        .settings
        .provider_model_preferences
        .as_ref()
        .and_then(|all| all.get(id));
    let favorites: Vec<&str> = config
        .settings
        .favorites
        .iter()
        .flatten()
        .filter(|favorite| favorite.provider == *id)
        .map(|favorite| favorite.model.as_str())
        .collect();

    let mut known: Vec<Known> = found
        .models
        .iter()
        .filter(|model| !model.is_custom)
        .map(|model| Known {
            slug: model.slug.clone(),
            name: model.name.clone(),
            is_custom: false,
            capabilities: model.capabilities.as_ref(),
        })
        .collect();
    // The settings know the user's own models before the next check of the program does.
    for entry in &own {
        if known.iter().all(|model| model.slug != entry.slug) {
            known.push(Known {
                slug: entry.slug.clone(),
                name: entry.name.clone().unwrap_or_else(|| entry.slug.clone()),
                is_custom: true,
                capabilities: entry.capabilities.as_ref(),
            });
        }
    }
    // A favorite the program lists no more needs a row, or its star could never be taken away.
    for slug in &favorites {
        if known.iter().all(|model| model.slug != *slug) {
            known.push(Known {
                slug: (*slug).to_owned(),
                name: (*slug).to_owned(),
                is_custom: false,
                capabilities: None,
            });
        }
    }

    let some_reason = found
        .models
        .iter()
        .any(|model| has_reasoning(model.capabilities.as_ref()));
    let options_from = |model: &Known| {
        let wanted = descriptors(model.capabilities);
        if !model.is_custom || wanted.is_empty() {
            return None;
        }
        let same = found
            .models
            .iter()
            .find(|other| !other.is_custom && descriptors(other.capabilities.as_ref()) == wanted);
        same.map(|other| other.slug.clone())
    };
    let mut models: Vec<Model> = known
        .iter()
        .map(|model| {
            let mut notes = Vec::new();
            if has_fast_mode(model.capabilities) {
                notes.push("Fast mode");
            }
            // Reasoning is the rule, so only its absence is said, and only where it was looked for.
            if some_reason
                && !model.is_custom
                && model.capabilities.is_some()
                && !ALIASES.contains(&model.slug.as_str())
                && !has_reasoning(model.capabilities)
            {
                notes.push("No reasoning");
            }
            Model {
                hidden: !model.is_custom
                    && preferences.is_some_and(|held| held.hidden_models.contains(&model.slug)),
                favorite: favorites.contains(&model.slug.as_str()),
                options_from: options_from(model),
                slug: model.slug.clone(),
                name: model.name.clone(),
                is_custom: model.is_custom,
                notes,
            }
        })
        .collect();
    let place = |slug: &str| {
        let order = preferences.map(|held| held.model_order.as_slice());
        let place = order.unwrap_or_default().iter().position(|at| at == slug);
        place.unwrap_or(usize::MAX)
    };
    models.sort_by_key(|model| (group(model), place(&model.slug)));
    models
}

const fn group(model: &Model) -> u8 {
    match (model.favorite, model.hidden) {
        (true, _) => 0,
        (false, false) => 1,
        (false, true) => 2,
    }
}

// ── What the user does ───────────────────────────────────────────────────────────────────────

fn slug(name: &str) -> String {
    let mut slug = String::new();
    for character in name.trim().to_lowercase().chars() {
        if character.is_ascii_alphanumeric() {
            slug.push(character);
        } else if !slug.is_empty() && !slug.ends_with('_') {
            slug.push('_');
        }
    }
    slug.truncate(MAX_SLUG);
    slug.truncate(slug.trim_end_matches('_').len());
    slug
}

/// Whether another account keeps its sign-in in `~/<folder>`, however its path is written.
fn is_folder_used(config: &ServerConfig, folder: &str) -> bool {
    let tail = folder.trim_start_matches('~');
    let is_it = |path: &str| {
        let path = path.trim().replace('\\', "/").to_lowercase();
        path.trim_end_matches('/').ends_with(tail)
    };
    config.settings.provider_instances.values().any(|held| {
        ["homePath", "shadowHomePath"].iter().any(|key| {
            let path = held.config.as_ref().and_then(|config| config.get(*key));
            path.and_then(Value::as_str).is_some_and(is_it)
        })
    })
}

/// A new account with a folder of its own for the program's sign-in. The program makes the folder.
///
/// # Errors
/// When no id can be made of the name.
pub fn add(
    config: &ServerConfig,
    agent: Agent,
    name: &str,
    color: Option<String>,
) -> Result<(ProviderInstanceId, ServerUpdateSettingsInput), AccountError> {
    let slug = match slug(name) {
        slug if slug.is_empty() => "account".to_owned(),
        slug => slug,
    };
    let mut number = 1_u32;
    let (id, folder) = loop {
        let suffix = if number == 1 {
            String::new()
        } else {
            format!("_{number}")
        };
        let room = MAX_ID - agent.driver().len() - 1 - suffix.len();
        let slug = slug.get(..room).unwrap_or(&slug);
        let id = format!("{}_{slug}{suffix}", agent.driver());
        let folder = agent
            .folders()
            .map(|(key, parent)| (key, format!("{parent}/{slug}{suffix}")));
        let is_free = provider(config, &id).is_none()
            && saved(config, &id).is_none()
            && !folder
                .as_ref()
                .is_some_and(|(_, folder)| is_folder_used(config, folder));
        if is_free {
            break (id, folder);
        }
        number += 1;
    };

    let mut settings = Map::new();
    if agent == Agent::Codex {
        settings.insert("setupMode".to_owned(), "existing".into());
    }
    if let Some((key, folder)) = folder {
        settings.insert(key.to_owned(), folder.into());
    }
    let driver = ProviderDriverKind::new(agent.driver()).map_err(|_| AccountError::Name)?;
    let id = ProviderInstanceId::new(id).map_err(|_| AccountError::Name)?;
    let instance = ProviderInstanceConfig {
        display_name: Some(name.trim().to_owned()).filter(|name| !name.is_empty()),
        accent_color: color,
        enabled: Some(true),
        config: (!settings.is_empty()).then_some(Value::Object(settings)),
        ..blank(driver)
    };
    let create = ProviderInstanceMutation::Member0(ProviderInstanceMutationMember0 {
        operation: lit::Create,
        instance_id: id.clone(),
        instance,
    });
    Ok((
        id,
        request(ClientServerSettingsPatch::default(), Some(create)),
    ))
}

fn kept_environment(
    held: &[ProviderInstanceEnvironmentVariable],
    next: Vec<Variable>,
) -> Vec<ProviderInstanceEnvironmentVariable> {
    next.into_iter()
        .map(|variable| {
            let untouched = held.iter().find(|old| {
                old.name == variable.name
                    && old.sensitive
                    && variable.sensitive
                    && variable.value.is_empty()
            });
            untouched
                .cloned()
                .unwrap_or(ProviderInstanceEnvironmentVariable {
                    name: variable.name,
                    value: EnvironmentValue::Text(variable.value),
                    sensitive: variable.sensitive,
                    value_redacted: None,
                })
        })
        .collect()
}

fn entries(instance: &mut ProviderInstanceConfig) -> &mut Map<String, Value> {
    let config = instance.config.get_or_insert_default();
    if !config.is_object() {
        *config = Value::Object(Map::new());
    }
    match config {
        Value::Object(entries) => entries,
        _ => unreachable!("made an object above"),
    }
}

/// Changes an account and leaves the rest as the server holds it.
///
/// # Errors
/// When the account is gone.
pub fn change(
    config: &ServerConfig,
    id: &str,
    change: Change,
) -> Result<ServerUpdateSettingsInput, AccountError> {
    let (id, mut instance) = held(config, id)?;
    if let Some(name) = change.name {
        instance.display_name = Some(name.trim().to_owned()).filter(|name| !name.is_empty());
    }
    if let Some(color) = change.color {
        instance.accent_color = color;
    }
    if let Some(enabled) = change.enabled {
        instance.enabled = Some(enabled);
        // An older place of the same switch, where "off" would win.
        if let Some(Value::Object(entries)) = &mut instance.config {
            entries.shift_remove("enabled");
        }
    }
    if let Some(allowed) = change.usage_access {
        instance.usage_access = Some(if allowed {
            ProviderUsageAccess::Allowed
        } else {
            ProviderUsageAccess::Denied
        });
    }
    if let Some(next) = change.environment {
        let held = instance.environment.take().unwrap_or_default();
        instance.environment = Some(kept_environment(&held, next));
    }
    if let Some(next) = change.settings {
        let entries = entries(&mut instance);
        for key in shown(entries).into_keys() {
            if !next.contains_key(&key) {
                entries.shift_remove(&key);
            }
        }
        for (key, value) in next {
            let untouched =
                value == SAVED && entries.get(&key).is_some_and(|held| is_secret(&key, held));
            if !untouched {
                entries.insert(key, value.into());
            }
        }
    }
    Ok(request(
        ClientServerSettingsPatch::default(),
        Some(upsert(id, instance)),
    ))
}

/// Lets a project use an account like all others, or do without it.
///
/// # Errors
/// When the account is gone.
pub fn use_in_project(
    config: &ServerConfig,
    id: &str,
    project: &str,
    used: bool,
) -> Result<ServerUpdateSettingsInput, AccountError> {
    let (id, _) = held(config, id)?;
    let all = &config.settings.project_settings_overrides;
    let own = all.iter().find(|(known, _)| known.as_str() == project);
    // The patch replaces all the project says for itself, so the rest goes along.
    let mut own = match own.map(|(_, own)| serde_json::to_value(own)) {
        Some(Ok(Value::Object(own))) => own,
        _ => Map::new(),
    };
    let mut accounts = match own.shift_remove("providerInstances") {
        Some(Value::Object(accounts)) => accounts,
        _ => Map::new(),
    };
    if used {
        accounts.shift_remove(id.as_str());
    } else {
        accounts.insert(id.as_str().to_owned(), json!({"enabled": false}));
    }
    if !accounts.is_empty() {
        own.insert("providerInstances".to_owned(), accounts.into());
    }
    let own = if own.is_empty() {
        Value::Null
    } else {
        own.into()
    };
    let patch = json!({"projectSettingsOverrides": {project: own}});
    let patch = serde_json::from_value(patch).map_err(|_| AccountError::Gone)?;
    Ok(request(patch, None))
}

/// Takes an account out of the settings: an added one is gone, a vendor's first one is as it came.
/// The program's folder with its sign-in stays.
///
/// # Errors
/// When the account is gone.
pub fn remove(config: &ServerConfig, id: &str) -> Result<ServerUpdateSettingsInput, AccountError> {
    let (instance_id, _) = held(config, id)?;
    let remove = ProviderInstanceMutation::Member2(ProviderInstanceMutationMember2 {
        operation: lit::Remove,
        instance_id,
    });
    Ok(request(ClientServerSettingsPatch::default(), Some(remove)))
}

/// Starts every new chat with this account; None lets Vanish choose. The model and its options stay
/// when the account before was one of the same vendor's that has the model too.
///
/// # Errors
/// When the account is gone or offers no model.
pub fn set_default(
    config: &ServerConfig,
    id: Option<&str>,
) -> Result<ServerUpdateSettingsInput, AccountError> {
    let selection = id.map(|id| selection(config, id)).transpose()?;
    Ok(request(
        ClientServerSettingsPatch {
            default_model_selection: Some(selection),
            ..ClientServerSettingsPatch::default()
        },
        None,
    ))
}

fn selection(config: &ServerConfig, id: &str) -> Result<ModelSelection, AccountError> {
    let found = provider(config, id).ok_or(AccountError::Gone)?;
    let models = models(config, found);
    if let Some(before) = &config.settings.default_model_selection
        && provider(config, before.instance_id.as_str())
            .is_some_and(|other| other.driver == found.driver)
        && models.iter().any(|model| model.slug == before.model)
    {
        return Ok(ModelSelection {
            instance_id: found.instance_id.clone(),
            ..before.clone()
        });
    }
    // Favorites come first.
    let first = models.iter().find(|model| model.favorite || !model.hidden);
    Ok(ModelSelection {
        instance_id: found.instance_id.clone(),
        model: first.ok_or(AccountError::NoModel)?.slug.clone(),
        options: None,
    })
}

/// Changes the models of an account.
///
/// # Errors
/// When the account or the model is gone, or a model is added twice.
pub fn change_models(
    config: &ServerConfig,
    id: &str,
    change: ModelChange,
) -> Result<ServerUpdateSettingsInput, AccountError> {
    let found = provider(config, id).ok_or(AccountError::Gone)?;
    let account = &found.instance_id;
    let models = models(config, found);
    let favorite = |model: String, favorite: bool| ClientServerSettingsPatchSetModelFavoritesItem {
        provider: account.clone(),
        model,
        favorite,
    };
    let order = |slugs: Vec<String>| ClientServerSettingsPatchSetProviderModelOrder {
        provider: account.clone(),
        model_order: slugs,
    };
    let mut patch = ClientServerSettingsPatch::default();
    let own = own_models(saved(config, id));
    let own = match change {
        ModelChange::Hide { slugs, hidden } => {
            patch.set_models_hidden = Some(
                slugs
                    .into_iter()
                    .map(|model| ClientServerSettingsPatchSetModelsHiddenItem {
                        provider: account.clone(),
                        model,
                        hidden,
                    })
                    .collect(),
            );
            None
        }
        ModelChange::Favorite { slug, favorite: on } => {
            patch.set_model_favorites = Some(vec![favorite(slug, on)]);
            None
        }
        ModelChange::Move { slug, down } => {
            let at = models.iter().position(|model| model.slug == slug);
            let at = at.ok_or(AccountError::ModelGone)?;
            let to = if down {
                at.checked_add(1)
            } else {
                at.checked_sub(1)
            };
            let mut slugs: Vec<String> = models.iter().map(|model| model.slug.clone()).collect();
            if let Some(to) = to
                && models
                    .get(to)
                    .is_some_and(|other| group(other) == group(&models[at]))
            {
                slugs.swap(at, to);
            }
            patch.set_provider_model_order = Some(order(slugs));
            None
        }
        ModelChange::Add { slug } => {
            if models.iter().any(|model| model.slug == slug) {
                return Err(AccountError::ModelExists);
            }
            let entry = CustomModelEntry {
                slug,
                name: None,
                capabilities: None,
            };
            Some(own.into_iter().chain([entry]).collect())
        }
        ModelChange::Edit {
            slug,
            name,
            options_from,
        } => {
            let mut own = own;
            let entry = own.iter_mut().find(|entry| entry.slug == slug);
            let entry = entry.ok_or(AccountError::ModelGone)?;
            let name = name.trim();
            entry.name = (!name.is_empty() && name != slug).then(|| name.to_owned());
            let before = models.iter().find(|model| model.slug == slug);
            if before.is_none_or(|model| model.options_from != options_from) {
                let from = options_from.as_deref();
                let from = found
                    .models
                    .iter()
                    .find(|model| Some(model.slug.as_str()) == from);
                entry.capabilities = from.and_then(|model| model.capabilities.clone());
            }
            Some(own)
        }
        ModelChange::Remove { slug } => {
            let left = |model: &&Model| model.slug != slug;
            let slugs = models.iter().filter(left).map(|model| model.slug.clone());
            patch.set_provider_model_order = Some(order(slugs.collect()));
            patch.set_model_favorites = Some(vec![favorite(slug.clone(), false)]);
            Some(own.into_iter().filter(|entry| entry.slug != slug).collect())
        }
    };
    let mutation = match own {
        None => None,
        Some(own) => {
            let (id, mut instance) = held(config, id)?;
            entries(&mut instance).insert("customModels".to_owned(), own_as_saved(own));
            Some(upsert(id, instance))
        }
    };
    Ok(request(patch, mutation))
}

/// A model that has nothing but its id is saved as that id.
fn own_as_saved(own: Vec<CustomModelEntry>) -> Value {
    own.into_iter()
        .map(|entry| match (&entry.name, &entry.capabilities) {
            (None, None) => Value::String(entry.slug),
            _ => serde_json::to_value(&entry).unwrap_or(Value::String(entry.slug)),
        })
        .collect()
}

// ── The program ──────────────────────────────────────────────────────────────────────────────

/// Whether the program should be brought to another version.
#[must_use]
pub fn update(found: &ServerProvider) -> Option<Update> {
    let advisory = found.version_advisory.as_ref();
    let compatibility = found.compatibility_advisory.as_ref();
    let newest_fails = compatibility.is_some_and(|known| {
        matches!(
            known.latest_version_status,
            Some(Compatibility::Broken | Compatibility::Unsupported)
        )
    });
    let command = advisory.and_then(|advisory| advisory.update_command.clone());
    let can_update = advisory.is_some_and(|advisory| advisory.can_update);
    let (stage, progress) = match &found.update_state {
        Some(state) if matches!(state.status, Updating::Queued | Updating::Running) => {
            (UpdateStage::Running, None)
        }
        Some(state) if matches!(state.status, Updating::Failed | Updating::Unchanged) => {
            (UpdateStage::Failed, state.message.clone())
        }
        _ => (UpdateStage::Idle, None),
    };

    if let Some(known) = compatibility.filter(|_| found.enabled)
        && matches!(
            known.status,
            Compatibility::Graceful | Compatibility::Unsupported | Compatibility::Broken
        )
    {
        let target = known.recommended_version.clone();
        let newest = advisory.filter(|advisory| advisory.status == Advisory::BehindLatest);
        let to_newest = target.is_none() && !newest_fails && newest.is_some();
        return Some(Update {
            version: target
                .clone()
                .or_else(|| newest.filter(|_| to_newest)?.latest_version.clone()),
            can_update: if target.is_some() {
                advisory.is_some_and(|advisory| advisory.can_install_version == Some(true))
            } else {
                to_newest && can_update
            },
            command: command.filter(|_| to_newest),
            required: known.status != Compatibility::Graceful,
            stage,
            message: progress.or_else(|| known.message.clone()),
            target,
        });
    }
    let is_broken = found.enabled
        && found.installed
        && found.version.is_none()
        && found.status == ServerProviderState::Error
        && found
            .message
            .as_ref()
            .is_some_and(|message| message.contains(MISSING_FILES));
    if newest_fails {
        return None;
    }
    if advisory.is_some_and(|advisory| advisory.status == Advisory::BehindLatest) || is_broken {
        return Some(Update {
            version: advisory.and_then(|advisory| advisory.latest_version.clone()),
            can_update,
            command,
            required: is_broken,
            stage,
            message: progress
                .or_else(|| is_broken.then(|| "Files it needs to start are missing.".to_owned())),
            target: None,
        });
    }
    None
}

/// The request behind the button of [`update`].
///
/// # Errors
/// When the account is gone or there is nothing to update to.
pub fn update_request(
    config: &ServerConfig,
    id: &str,
) -> Result<ServerProviderUpdateInput, AccountError> {
    let found = provider(config, id).ok_or(AccountError::Gone)?;
    Ok(ServerProviderUpdateInput {
        provider: found.driver.clone(),
        target_version: update(found).ok_or(AccountError::NoUpdate)?.target,
        instance_id: Some(found.instance_id.clone()),
    })
}
