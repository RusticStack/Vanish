//! Accounts, their models and what can be chosen for them.

use std::collections::HashMap;

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use vanish_contracts::{
    DateTimeUtc, HttpQuotaAccountWindowsItemKind as LimitKind, ModelCapabilities, ModelSelection,
    OrchestrationV2RunStatus as RunStatus, OrchestrationV2ThreadHistoryOrigin as HistoryOrigin,
    ProviderInstanceId, ProviderInteractionMode, ProviderOptionDescriptor, ProviderOptionSelection,
    ProviderOptionSelectionValue, ProviderOptionSelections, RuntimeMode,
    SelectProviderOptionDescriptorRole as Role, ServerProvider, ServerProviderAuthStatus as Auth,
    ServerProviderAvailability as Availability, ServerProviderModel, ServerProviderState as State,
    ServerProviderWorkspaceSnapshot,
};

use super::turn::{active_run, session};
use crate::chat::{ChatData, Run};
use crate::{ProjectShell, ServerConfig, Threads};

/// UTF-16 units of a model's name in the settings.
const MAX_CUSTOM_MODEL: usize = 256;
const ALL_MODES: [RuntimeMode; 4] = [
    RuntimeMode::ApprovalRequired,
    RuntimeMode::AutoAcceptEdits,
    RuntimeMode::Auto,
    RuntimeMode::FullAccess,
];
const TURNED_OFF: &str = "Turned off in the settings";
/// How providers call their choice of effort when they do not mark it.
pub(crate) const REASONING_IDS: [&str; 6] = [
    "reasoningEffort",
    "effort",
    "reasoning",
    "variant",
    "reasoning_effort",
    "thinking_level",
];
/// Short names of Codex models that older chats and settings hold.
const CODEX_ALIASES: &[(&str, &str)] = &[
    ("gpt-5-codex", "gpt-5.4"),
    ("5.4", "gpt-5.4"),
    ("5.3", "gpt-5.3-codex"),
    ("gpt-5.3", "gpt-5.3-codex"),
    ("5.3-spark", "gpt-5.3-codex-spark"),
    ("gpt-5.3-spark", "gpt-5.3-codex-spark"),
];

/// The program behind an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Driver {
    Claude,
    Codex,
    Antigravity,
    /// The server's own agent, for trying the app without an account. Only a server that was
    /// started for it lists it.
    Replay,
}

impl Driver {
    fn read(driver: &str) -> Option<Self> {
        match driver {
            "claudeAgent" => Some(Self::Claude),
            "codex" => Some(Self::Codex),
            "antigravity" => Some(Self::Antigravity),
            "devReplay" => Some(Self::Replay),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::Codex => "Codex",
            Self::Antigravity => "Antigravity",
            Self::Replay => "Replay",
        }
    }
}

/// A provider signed in with one account.
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderInstance {
    pub instance: String,
    pub driver: Driver,
    pub label: String,
    /// Why its models cannot be used now.
    pub problem: Option<String>,
    pub models: Vec<Model>,
    pub runtime_modes: Vec<RuntimeMode>,
    pub supports_plan: bool,
    pub limits: Vec<UsageWindow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Model {
    pub slug: String,
    pub name: String,
    pub sub_provider: Option<String>,
    pub is_new: bool,
    pub is_legacy: bool,
    pub options: Vec<ModelOption>,
}

/// Something a model lets one choose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelOption {
    pub id: String,
    pub label: String,
    pub kind: OptionKind,
    pub role: Option<OptionRole>,
    pub choices: Vec<OptionChoice>,
    pub default_value: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptionKind {
    Select,
    /// On or off, as `true` and `false`.
    Boolean,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptionRole {
    Reasoning,
    /// The agent's own session mode, which can skip approvals.
    Mode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionChoice {
    pub id: String,
    pub label: String,
    pub description: Option<String>,
}

/// A limit of the account, as the official program reports it.
#[derive(Debug, Clone, PartialEq)]
pub struct UsageWindow {
    pub id: String,
    pub label: String,
    pub used_percent: f64,
    /// Epoch milliseconds.
    pub resets_at: Option<i64>,
}

/// The chosen account, model and options. Options are what the user chose, never the defaults.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Selection {
    pub instance: String,
    pub model: String,
    pub options: Vec<OptionValue>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OptionValue {
    pub id: String,
    pub value: String,
}

impl Selection {
    #[must_use]
    pub fn read(selection: &ModelSelection) -> Self {
        let options = selection.options.iter().flat_map(|options| &options.0);
        Self {
            instance: selection.instance_id.as_str().to_owned(),
            model: selection.model.clone(),
            options: options
                .map(|option| OptionValue {
                    id: option.id.clone(),
                    value: match &option.value {
                        ProviderOptionSelectionValue::Text(text) => text.clone(),
                        ProviderOptionSelectionValue::Flag(flag) => flag.to_string(),
                    },
                })
                .collect(),
        }
    }
}

pub(crate) fn provider<'a>(config: &'a ServerConfig, instance: &str) -> Option<&'a ServerProvider> {
    config
        .providers
        .iter()
        .find(|provider| provider.instance_id.as_str() == instance)
}

fn slug_name(slug: &str) -> String {
    let mut spaced = String::with_capacity(slug.len() + 4);
    let mut previous = ' ';
    for character in slug.chars() {
        let word = matches!(character, '_' | '-');
        if previous.is_ascii_lowercase() && character.is_ascii_uppercase() {
            spaced.push(' ');
        }
        let shown = if word { ' ' } else { character };
        if previous == ' ' {
            spaced.extend(shown.to_uppercase());
        } else {
            spaced.push(shown);
        }
        previous = shown;
    }
    spaced.trim().to_owned()
}

/// The name of an account: its own, or the one of its program.
pub(crate) fn provider_label(provider: &ServerProvider) -> String {
    let driver = provider.driver.as_str();
    let kind =
        Driver::read(driver).map_or_else(|| slug_name(driver), |kind| kind.name().to_owned());
    let own = provider.display_name.as_deref().map_or("", str::trim);
    if !own.is_empty() && own != kind {
        return own.to_owned();
    }
    if provider.instance_id.as_str() != driver {
        let name = slug_name(provider.instance_id.as_str());
        if !name.is_empty() {
            return name;
        }
    }
    kind
}

/// Whether its models can be chosen. A check that only failed keeps those of an earlier one.
fn is_ready(provider: &ServerProvider) -> bool {
    provider.availability != Some(Availability::Unavailable)
        && (provider.status == State::Ready
            || provider.models_retained == Some(true)
            || (provider.status == State::Warning
                && provider.installed
                && provider.auth.status == Auth::Authenticated
                && !provider.models.is_empty()))
}

/// Why the models of an account cannot be used now.
pub(crate) fn provider_problem(provider: &ServerProvider) -> Option<String> {
    if !provider.enabled {
        return Some(TURNED_OFF.to_owned());
    }
    if is_ready(provider) {
        return None;
    }
    if !provider.installed {
        return Some("Not installed".to_owned());
    }
    if provider.auth.status == Auth::Unauthenticated {
        return Some("Not signed in".to_owned());
    }
    let said = provider
        .unavailable_reason
        .as_ref()
        .or(provider.message.as_ref());
    Some(said.map_or_else(|| "Not available".to_owned(), ToString::to_string))
}

/// Whether an account may be used in a project.
fn is_enabled(config: &ServerConfig, project: Option<&str>, provider: &ServerProvider) -> bool {
    let of_project = project
        .and_then(|project| overrides(config, project))
        .and_then(|overrides| overrides.provider_instances.as_ref())
        .and_then(|instances| instances.get(&provider.instance_id))
        .and_then(|instance| instance.enabled);
    provider.enabled && of_project != Some(false)
}

fn overrides<'a>(
    config: &'a ServerConfig,
    project: &str,
) -> Option<&'a vanish_contracts::ServerSettingsFullWireProjectSettingsOverridesValue> {
    config
        .settings
        .project_settings_overrides
        .iter()
        .find(|(id, _)| id.as_str() == project)
        .map(|(_, overrides)| overrides)
}

fn default_choice(select: &vanish_contracts::SelectProviderOptionDescriptor) -> Option<String> {
    let offered = |id: &String| {
        select.options.iter().any(|option| option.id == *id)
            && !select
                .prompt_injected_values
                .as_ref()
                .is_some_and(|values| values.contains(id))
    };
    select.current_value.clone().filter(offered).or_else(|| {
        let mut options = select.options.iter();
        options
            .find(|option| option.is_default == Some(true))
            .map(|option| option.id.clone())
    })
}

fn options(capabilities: Option<&ModelCapabilities>) -> Vec<ModelOption> {
    let descriptors = capabilities.and_then(|found| found.option_descriptors.as_ref());
    descriptors
        .into_iter()
        .flatten()
        .filter_map(|descriptor| match descriptor {
            ProviderOptionDescriptor::Select(select) => {
                let injected = select.prompt_injected_values.as_deref().unwrap_or_default();
                let choices: Vec<OptionChoice> = select
                    .options
                    .iter()
                    // The agent is planned with by the plan mode; injected values are typed.
                    .filter(|option| !injected.contains(&option.id))
                    .filter(|option| select.id != "agent" || option.id != "plan")
                    .map(|option| OptionChoice {
                        id: option.id.clone(),
                        label: option.label.clone(),
                        description: option.description.clone(),
                    })
                    .collect();
                (!choices.is_empty()).then(|| ModelOption {
                    id: select.id.clone(),
                    label: select.label.clone(),
                    kind: OptionKind::Select,
                    role: match select.role {
                        Some(Role::Mode) => Some(OptionRole::Mode),
                        Some(Role::Reasoning) => Some(OptionRole::Reasoning),
                        None => REASONING_IDS
                            .contains(&select.id.as_str())
                            .then_some(OptionRole::Reasoning),
                    },
                    choices,
                    default_value: default_choice(select),
                })
            }
            ProviderOptionDescriptor::Boolean(boolean) => Some(ModelOption {
                id: boolean.id.clone(),
                label: boolean.label.clone(),
                kind: OptionKind::Boolean,
                role: boolean.role.as_ref().map(|_| OptionRole::Mode),
                choices: Vec::new(),
                default_value: Some((boolean.current_value == Some(true)).to_string()),
            }),
            #[expect(unreachable_patterns, reason = "newer servers can send more kinds")]
            _ => None,
        })
        .collect()
}

fn listed(model: &ServerProviderModel) -> Model {
    Model {
        slug: model.slug.clone(),
        name: model.name.clone(),
        sub_provider: model.sub_provider.clone(),
        is_new: model.badge.is_some(),
        is_legacy: model.is_legacy == Some(true),
        options: options(model.capabilities.as_ref()),
    }
}

/// The models the user added in the settings.
fn custom_models(config: &ServerConfig, provider: &ServerProvider) -> Vec<Model> {
    if provider.driver.as_str() == "antigravity" {
        return Vec::new();
    }
    let entries = config
        .settings
        .provider_instances
        .get(&provider.instance_id)
        .and_then(|instance| instance.config.as_ref())
        .and_then(|config| config.get("customModels"))
        .and_then(Value::as_array);
    entries
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let slug = entry
                .as_str()
                .or_else(|| entry.get("slug")?.as_str())?
                .trim();
            if slug.is_empty() || slug.encode_utf16().count() > MAX_CUSTOM_MODEL {
                return None;
            }
            let name = entry
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|name| !name.is_empty());
            let capabilities = entry
                .get("capabilities")
                .and_then(|value| serde_json::from_value::<ModelCapabilities>(value.clone()).ok());
            Some(Model {
                slug: slug.to_owned(),
                name: name.unwrap_or(slug).to_owned(),
                sub_provider: None,
                is_new: false,
                is_legacy: false,
                options: options(capabilities.as_ref()),
            })
        })
        .collect()
}

/// The models of an account in the user's order. `kept` is listed although it is hidden or gone.
fn models(config: &ServerConfig, provider: &ServerProvider, kept: Option<&str>) -> Vec<Model> {
    let preferences = config
        .settings
        .provider_model_preferences
        .as_ref()
        .and_then(|preferences| {
            preferences
                .iter()
                .find(|(id, _)| id.as_str() == provider.instance_id.as_str())
        })
        .map(|(_, preferences)| preferences);
    let hidden = |slug: &str| {
        preferences.is_some_and(|preferences| preferences.hidden_models.iter().any(|m| m == slug))
    };
    let mut models: Vec<Model> = Vec::new();
    let built_in = provider.models.iter().filter(|model| !model.is_custom);
    for model in built_in.map(listed) {
        if !hidden(&model.slug) || kept == Some(model.slug.as_str()) {
            models.push(model);
        }
    }
    for custom in custom_models(config, provider) {
        let known = provider
            .models
            .iter()
            .any(|model| !model.is_custom && model.slug == custom.slug);
        if !known && !models.iter().any(|model| model.slug == custom.slug) {
            models.push(custom);
        }
    }
    if let Some(preferences) = preferences {
        let order: HashMap<&str, usize> = preferences
            .model_order
            .iter()
            .enumerate()
            .map(|(place, slug)| (slug.as_str(), place))
            .collect();
        models.sort_by_key(|model| *order.get(model.slug.as_str()).unwrap_or(&usize::MAX));
    }
    if let Some(slug) = kept.map(str::trim).filter(|slug| !slug.is_empty())
        && resolve_model(provider, &models, slug).is_none()
    {
        models.push(Model {
            slug: slug.to_owned(),
            name: slug.to_owned(),
            sub_provider: None,
            is_new: false,
            is_legacy: false,
            options: Vec::new(),
        });
    }
    models
}

/// The slug under which a model is listed: by its slug, its name or another name it has.
fn resolve_model(provider: &ServerProvider, models: &[Model], wanted: &str) -> Option<String> {
    let listed = models
        .iter()
        .map(|model| (model.slug.as_str(), model.name.as_str()));
    find_model(provider, listed, wanted).map(str::to_owned)
}

/// The slug of the model that `wanted` means, by slug, name or alias. `listed` has the slug and
/// the name of each model to choose from.
pub(crate) fn find_model<'a>(
    provider: &'a ServerProvider,
    listed: impl Iterator<Item = (&'a str, &'a str)> + Clone,
    wanted: &str,
) -> Option<&'a str> {
    let wanted = wanted.trim();
    let of_slug = |wanted: &str| {
        let mut slugs = listed.clone().map(|(slug, _)| slug);
        slugs.find(|slug| *slug == wanted)
    };
    let of_name = || {
        let mut listed = listed.clone();
        let named = listed.find(|(_, name)| name.eq_ignore_ascii_case(wanted));
        named.map(|(slug, _)| slug)
    };
    let of_alias = || {
        provider.models.iter().find_map(|model| {
            let mut aliases = model.aliases.iter().flatten();
            aliases
                .any(|alias| alias.eq_ignore_ascii_case(wanted))
                .then(|| of_slug(&model.slug))?
        })
    };
    let of_codex = || {
        let mut aliases = CODEX_ALIASES.iter();
        let (_, slug) = aliases.find(|(alias, _)| *alias == wanted)?;
        of_slug(slug).filter(|_| provider.driver.as_str() == "codex")
    };
    of_slug(wanted)
        .or_else(of_name)
        .or_else(of_alias)
        .or_else(of_codex)
}

/// The limits of an account, as the server reports them.
fn limits(provider: &ServerProvider) -> Vec<UsageWindow> {
    let windows = provider.usage_limits.as_ref().map(|limits| &limits.windows);
    windows
        .into_iter()
        .flatten()
        .map(|window| UsageWindow {
            id: window.id.clone(),
            label: window.label.clone(),
            used_percent: window.used_percent.clamp(0.0, 100.0),
            resets_at: window
                .resets_at
                .as_deref()
                .and_then(DateTimeUtc::parse)
                .map(|at| at.epoch_millis()),
        })
        .collect()
}

/// The accounts to choose from in a project. `selection` stays listed whatever became of it.
#[must_use]
pub fn providers(
    config: &ServerConfig,
    project: Option<&str>,
    selection: Option<&Selection>,
) -> Vec<ProviderInstance> {
    let mut groups: IndexMap<&str, Vec<ProviderInstance>> = IndexMap::new();
    for provider in &config.providers {
        let Some(driver) = Driver::read(provider.driver.as_str()) else {
            continue;
        };
        let instance = provider.instance_id.as_str();
        let chosen = selection.filter(|selection| selection.instance == instance);
        let enabled = is_enabled(config, project, provider);
        if !enabled && chosen.is_none() {
            continue;
        }
        let entry = ProviderInstance {
            instance: instance.to_owned(),
            driver,
            label: provider_label(provider),
            problem: if enabled {
                provider_problem(provider)
            } else {
                Some(TURNED_OFF.to_owned())
            },
            models: models(config, provider, chosen.map(|chosen| chosen.model.as_str())),
            runtime_modes: runtime_modes(provider),
            supports_plan: supports_plan(provider),
            limits: limits(provider),
        };
        let group = groups.entry(provider.driver.as_str()).or_default();
        // The account that came with the program is first.
        if instance == provider.driver.as_str() {
            group.insert(0, entry);
        } else {
            group.push(entry);
        }
    }
    groups.into_values().flatten().collect()
}

fn supports_plan(provider: &ServerProvider) -> bool {
    provider.show_interaction_mode_toggle != Some(false)
}

fn runtime_modes(provider: &ServerProvider) -> Vec<RuntimeMode> {
    match &provider.supported_runtime_modes {
        Some(modes) if !modes.is_empty() => modes.clone(),
        _ => ALL_MODES.to_vec(),
    }
}

/// Models marked with a star, as `instance/slug`.
#[must_use]
pub fn favorites(config: &ServerConfig) -> Vec<String> {
    let favorites = config.settings.favorites.iter().flatten();
    favorites
        .map(|favorite| format!("{}/{}", favorite.provider.as_str(), favorite.model))
        .collect()
}

/// The selection as the server takes it: only options that the model has, in their own type.
///
/// # Errors
/// When the account has no usable name.
pub fn wire(
    config: Option<&ServerConfig>,
    selection: &Selection,
) -> Result<ModelSelection, String> {
    let instance_id = ProviderInstanceId::new(&selection.instance)
        .map_err(|_| "Choose a model first.".to_owned())?;
    let provider = config.and_then(|config| Some((config, provider(config, &selection.instance)?)));
    let listed = provider.map(|(config, provider)| {
        let models = models(config, provider, Some(&selection.model));
        let slug = resolve_model(provider, &models, &selection.model);
        let model = models
            .into_iter()
            .find(|model| Some(&model.slug) == slug.as_ref());
        (slug, model)
    });
    let (slug, model) = listed.unwrap_or_default();
    let known = model.as_ref().filter(|model| !model.options.is_empty());
    let mut chosen = selection.options.clone();
    // An effort level that became a switch of its own.
    let switch = known.is_some_and(|model| model.options.iter().any(|o| o.id == "ultracode"));
    if switch
        && let Some(effort) = chosen
            .iter_mut()
            .find(|o| o.id == "effort" && o.value == "ultracode")
    {
        "xhigh".clone_into(&mut effort.value);
        if !chosen.iter().any(|option| option.id == "ultracode") {
            chosen.push(OptionValue {
                id: "ultracode".to_owned(),
                value: "true".to_owned(),
            });
        }
    }
    let options: Vec<ProviderOptionSelection> = chosen
        .into_iter()
        .filter_map(|option| {
            let kind = match known {
                Some(model) => {
                    let offered = model.options.iter().find(|known| known.id == option.id)?;
                    let valid = offered.kind == OptionKind::Boolean
                        || offered
                            .choices
                            .iter()
                            .any(|choice| choice.id == option.value);
                    valid.then_some(offered.kind)?
                }
                // What is not known is sent as it was chosen.
                None if matches!(option.value.as_str(), "true" | "false") => OptionKind::Boolean,
                None => OptionKind::Select,
            };
            Some(ProviderOptionSelection {
                id: option.id,
                value: match kind {
                    OptionKind::Boolean => {
                        ProviderOptionSelectionValue::Flag(option.value == "true")
                    }
                    OptionKind::Select => ProviderOptionSelectionValue::Text(option.value),
                },
            })
        })
        .collect();
    Ok(ModelSelection {
        instance_id,
        model: slug.unwrap_or_else(|| selection.model.clone()),
        options: (!options.is_empty()).then_some(ProviderOptionSelections(options)),
    })
}

/// Whether every limit of an account that counts for all models leaves room.
fn has_room(provider: &ServerProvider, now: i64) -> bool {
    let limits = provider.usage_limits.as_ref();
    !limits.is_some_and(|limits| {
        limits.windows.iter().any(|window| {
            let resets = window.resets_at.as_deref();
            window.kind != LimitKind::Other
                && window.used_percent >= 100.0
                && resets
                    .and_then(DateTimeUtc::parse)
                    .is_some_and(|at| at.epoch_millis() > now)
        })
    })
}

fn default_model(config: &ServerConfig, provider: &ServerProvider) -> Option<String> {
    let models = models(config, provider, None);
    let built_in = |model: &&Model| {
        provider
            .models
            .iter()
            .any(|known| known.slug == model.slug && !known.is_custom)
    };
    let is_default = |model: &&Model| {
        provider
            .models
            .iter()
            .any(|known| known.slug == model.slug && known.is_default == Some(true))
    };
    models
        .iter()
        .filter(built_in)
        .find(is_default)
        .or_else(|| models.iter().find(built_in))
        .or_else(|| models.first())
        .map(|model| model.slug.clone())
}

/// What a new chat of a project starts with: the project's own choice, the one of the settings,
/// what the user took last, or the first account that works.
#[must_use]
pub fn default_selection(
    config: &ServerConfig,
    project: Option<&ProjectShell>,
    threads: &Threads,
    now: i64,
) -> Option<Selection> {
    let project_id = project.map(|project| project.id.as_str());
    let usable = |selection: &ModelSelection| {
        let provider = provider(config, selection.instance_id.as_str())?;
        let works = is_enabled(config, project_id, provider)
            && provider.availability != Some(Availability::Unavailable);
        works.then_some(provider)
    };
    let own = project_id
        .and_then(|id| overrides(config, id))
        .and_then(|overrides| overrides.default_model_selection.clone().flatten())
        .or_else(|| project.and_then(|project| project.default_model_selection.clone()));
    let set = own.or_else(|| config.settings.default_model_selection.clone());
    let last = || {
        threads
            .values()
            .filter(|thread| {
                thread.lineage.parent_thread_id.is_none()
                    && thread.latest_user_authored_message_at.flatten().is_some()
            })
            .max_by_key(|thread| thread.created_at.epoch_millis())
            .map(|thread| thread.model_selection.clone())
    };
    let wanted = set
        .or_else(last)
        .filter(|selection| usable(selection).is_some());
    if let Some(wanted) = wanted {
        let provider = usable(&wanted)?;
        let fallback = config.settings.fallback_model_selection.as_ref();
        let fallback = fallback.filter(|other| {
            !has_room(provider, now)
                && other.instance_id != wanted.instance_id
                && usable(other).is_some_and(|provider| {
                    provider_problem(provider).is_none() && has_room(provider, now)
                })
        });
        let mut selection = Selection::read(fallback.unwrap_or(&wanted));
        let provider = usable(fallback.unwrap_or(&wanted))?;
        let listed = models(config, provider, None);
        match resolve_model(provider, &listed, &selection.model) {
            Some(slug) => selection.model = slug,
            // A catalog that is read again can miss a model for a while.
            None if provider.driver.as_str() == "codex" => {}
            None => {
                selection.model = default_model(config, provider)?;
                selection.options.clear();
            }
        }
        return Some(selection);
    }
    let mut accounts = providers(config, project_id, None);
    accounts.sort_by_key(|account| account.problem.is_some());
    accounts.iter().find_map(|account| {
        let provider = provider(config, &account.instance)?;
        Some(Selection {
            instance: account.instance.clone(),
            model: default_model(config, provider)?,
            options: Vec::new(),
        })
    })
}

/// What a new chat may do without asking.
#[must_use]
pub fn default_runtime_mode(config: &ServerConfig, project: Option<&str>) -> RuntimeMode {
    project
        .and_then(|project| overrides(config, project))
        .and_then(|overrides| overrides.default_runtime_mode)
        .unwrap_or(config.settings.default_runtime_mode)
}

/// The mode an account can work in: the wanted one, or the first it has.
#[must_use]
pub fn allowed_runtime_mode(
    config: Option<&ServerConfig>,
    selection: Option<&Selection>,
    wanted: RuntimeMode,
) -> RuntimeMode {
    let provider = config
        .zip(selection)
        .and_then(|(config, selection)| provider(config, &selection.instance));
    let modes = provider.map_or_else(|| ALL_MODES.to_vec(), runtime_modes);
    if modes.contains(&wanted) {
        wanted
    } else {
        modes.first().copied().unwrap_or(wanted)
    }
}

/// Planning, where the account can do it.
#[must_use]
pub fn allowed_interaction_mode(
    config: Option<&ServerConfig>,
    selection: Option<&Selection>,
    wanted: ProviderInteractionMode,
) -> ProviderInteractionMode {
    let provider = config
        .zip(selection)
        .and_then(|(config, selection)| provider(config, &selection.instance));
    if provider.is_none_or(supports_plan) {
        wanted
    } else {
        ProviderInteractionMode::Default
    }
}

fn group_key(provider: &ServerProvider) -> Option<&str> {
    let continuation = provider.continuation.as_ref()?;
    Some(continuation.group_key.as_str())
}

/// The newest turn whose model has the conversation. The one a chat is handed over to counts from
/// then on, although its provider still starts.
pub(crate) fn last_begun(data: &ChatData) -> Option<&Run> {
    let mut runs = data.runs.values().rev();
    let found = runs.find(|run| {
        run.status != RunStatus::RolledBack
            && (run.started_at.is_some()
                || (run.status == RunStatus::Starting && run.context_handoff_id.is_some()))
    });
    found.map(|run| &**run)
}

/// Whether a message to `instance` goes on with the conversation the provider has, so that
/// nothing has to be handed over.
pub(crate) fn continues(data: &ChatData, config: &ServerConfig, instance: &str) -> bool {
    let Some(last) = last_begun(data) else {
        return true;
    };
    let before = last.model_selection.instance_id.as_str();
    if before == instance {
        return true;
    }
    provider(config, before)
        .zip(provider(config, instance))
        .is_some_and(|(before, after)| {
            before.driver == after.driver
                && group_key(before).is_some()
                && group_key(before) == group_key(after)
        })
}

/// Whether a chat that has begun can go on with another account or provider.
#[must_use]
pub fn can_switch_to(data: &ChatData, config: &ServerConfig, instance: &str) -> bool {
    let current = data.thread.model_selection.instance_id.as_str();
    if current == instance {
        return true;
    }
    let hands_over = if let Some(session) = session(data) {
        session
            .capabilities
            .sessions
            .supports_provider_switching_via_handoff
    } else if active_run(data).is_some() {
        false
    } else {
        data.runs.is_empty()
            || data.thread.history_origin == Some(HistoryOrigin::V1Import)
            || data
                .thread
                .active_provider_thread_id
                .as_ref()
                .and_then(|id| data.provider_threads.get(id.as_str()))
                .is_some_and(|thread| thread.app_thread_id.as_ref() == Some(&data.thread.id))
    };
    hands_over
        || provider(config, current)
            .zip(provider(config, instance))
            .is_some_and(|(before, after)| {
                before.driver == after.driver
                    && (group_key(before).is_none() || group_key(before) == group_key(after))
            })
}

/// What a provider found in one folder: its commands and skills there.
pub(crate) fn workspace<'a>(
    provider: &'a ServerProvider,
    folder: &str,
) -> Option<&'a ServerProviderWorkspaceSnapshot> {
    let snapshots = provider.workspace_snapshots.as_ref()?;
    let of = |found: &str| found == folder;
    snapshots
        .iter()
        .find(|snapshot| of(&snapshot.cwd))
        .or_else(|| {
            snapshots
                .iter()
                .find(|snapshot| snapshot.fallback_cwd.as_deref().is_some_and(of))
        })
}
