//! The models of Claude Code and what a selection means for it. Replaces `ClaudeModelCatalog.ts`,
//! `ClaudeModelManifest.ts`, `ClaudeCodeModelRoutes.ts` and `claudeModelOptions.ts`.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::Path;

use indexmap::IndexMap;
use regex_lite::Regex;
use serde::Deserialize;
use serde_json::Value;
use vanish_contracts::{
    CustomModelSetting, DateTimeUtc, ModelCapabilities, ProviderOptionChoice,
    ProviderOptionDescriptor, ProviderOptionSelection, SelectProviderOptionDescriptor,
    ServerProviderModel, ServerProviderUpdateRequiredModel, ServerProviderVersionAdvisory, lit,
};

use super::options::{
    self, choice, descriptors, flag, select, selected_flag, selected_text, toggle,
};
use super::{Versions, custom_models, plain_model};
use crate::{regex, version};

/// Claude Code's own names for the newest model of each family.
const FAMILIES: [&str; 4] = ["opus", "sonnet", "haiku", "fable"];
/// Claude Code's effort levels, lowest first.
const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
/// Settings that pick the backend, its region, or the model a family name stands for.
const MODEL_VARIABLES: [&str; 5] = [
    "ANTHROPIC_",
    "CLAUDE_CODE_USE_",
    "AWS_",
    "CLOUD_ML_",
    "VERTEX_",
];

// Cloud backends decorate Anthropic's ids: Bedrock adds a region prefix and a version
// ("us.anthropic.claude-opus-4-6-v1"), Vertex adds "@<date>".
regex!(CLOUD_PREFIX, r"^(?:[a-z-]+\.)?anthropic\.");
regex!(CLOUD_VERSION, r"-v\d+(?::\d+)?$");
regex!(CLOUD_DATE, r"@[^@]*$");
regex!(CONTEXT_WINDOW, r"\[[^\]]*\]$");
regex!(DATE, r"-\d{8}$");

/// How Claude Code takes the options of a model.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Runtime {
    /// The level sent for an effort option; `None` sends none.
    effort_map: IndexMap<String, Option<String>>,
    /// What an option's value adds to the model's name.
    model_suffixes: IndexMap<String, IndexMap<String, String>>,
    context_window_tokens: IndexMap<String, u64>,
    fixed_context_window_tokens: Option<u64>,
}

#[derive(Debug, Clone, PartialEq)]
struct Model {
    model: ServerProviderModel,
    runtime: Runtime,
    versions: Versions,
    /// What to send Claude Code instead of the slug, from its own list.
    api_model: Option<String>,
}

/// The models one account can choose from.
#[derive(Debug, Clone, PartialEq)]
pub struct ClaudeCatalog {
    models: Vec<Model>,
}

/// A row of the list Claude Code answers when it starts.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportedModel {
    pub value: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub resolved_model: Option<String>,
    #[serde(default)]
    pub supports_effort: Option<bool>,
    #[serde(default)]
    pub supported_effort_levels: Option<Vec<String>>,
}

/// Reads the rows of a reported list that have the known form.
#[must_use]
pub fn reported_models(list: &Value) -> Vec<ReportedModel> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| ReportedModel::deserialize(row).ok())
        .collect()
}

/// What Claude Code's own list adds to the shipped one.
#[derive(Debug, Default, PartialEq)]
pub struct Reported {
    pub models: Vec<ServerProviderModel>,
    /// The account's backend serves models that are not Anthropic's.
    pub has_other_models: bool,
}

/// A selection as Claude Code takes it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Selection {
    pub api_model: String,
    pub effort: Option<String>,
    pub ultrathink: bool,
    pub thinking: Option<bool>,
    pub fast_mode: Option<bool>,
    pub ultracode: Option<bool>,
    pub pinned_alias: Option<String>,
    pub context_window: Option<u64>,
}

fn without(pattern: &Regex, text: &str) -> String {
    pattern.replace(text, "").into_owned()
}

fn without_context_window(id: &str) -> String {
    without(&CONTEXT_WINDOW, id).trim().to_owned()
}

fn without_cloud_decoration(id: &str) -> String {
    let id = without(&CLOUD_PREFIX, id);
    let id = without(&CLOUD_VERSION, &id);
    without(&CLOUD_DATE, &id)
}

fn is_family(id: &str) -> bool {
    FAMILIES.contains(&id)
}

/// The shipped list keeps Ultracode as an effort level; the app shows it as a switch of its own.
fn with_ultracode_switch(capabilities: ModelCapabilities) -> ModelCapabilities {
    let mut list = capabilities.option_descriptors.unwrap_or_default();
    let position = list.iter().position(|descriptor| {
        matches!(descriptor, ProviderOptionDescriptor::Select(select)
            if select.id == "effort" && select.options.iter().any(|option| option.id == "ultracode"))
    });
    if let Some(position) = position
        && let ProviderOptionDescriptor::Select(effort) = &mut list[position]
    {
        let preset = effort.current_value.as_deref().or_else(|| {
            effort
                .options
                .iter()
                .find(|option| option.is_default == Some(true))
                .map(|option| option.id.as_str())
        });
        let by_default = preset == Some("ultracode");
        // Ultracode ran at `xhigh`, so its place and its default go there.
        if effort.options.iter().any(|option| option.id == "xhigh") {
            effort.options.retain(|option| option.id != "ultracode");
        }
        for option in &mut effort.options {
            if option.id == "ultracode" {
                *option = ProviderOptionChoice {
                    id: "xhigh".to_owned(),
                    label: "Extra High".to_owned(),
                    description: None,
                    is_default: option.is_default.filter(|is_default| *is_default),
                };
            } else if by_default {
                option.is_default = (option.id == "xhigh").then_some(true);
            } else {
                option.is_default = option.is_default.filter(|is_default| *is_default);
            }
        }
        if effort.current_value.as_deref() == Some("ultracode") {
            effort.current_value = Some("xhigh".to_owned());
        }
        list.insert(
            position + 1,
            ProviderOptionDescriptor::Boolean(vanish_contracts::BooleanProviderOptionDescriptor {
                id: "ultracode".to_owned(),
                label: "Ultracode".to_owned(),
                description: None,
                r#type: lit::Boolean,
                current_value: by_default.then_some(true),
                role: None,
            }),
        );
    }
    ModelCapabilities {
        option_descriptors: Some(list),
        ..capabilities
    }
}

fn effort_label(level: &str) -> &str {
    match level {
        "low" => "Low",
        "medium" => "Medium",
        "high" => "High",
        "xhigh" => "Extra High",
        "max" => "Max",
        other => other,
    }
}

impl ClaudeCatalog {
    /// The shipped models and the user's own.
    #[must_use]
    pub fn new(custom: &[CustomModelSetting], now: DateTimeUtc) -> Self {
        let mut models: Vec<Model> = super::catalog("claudeAgent")
            .into_iter()
            .flat_map(|catalog| catalog.models.iter().map(move |entry| (catalog, entry)))
            .map(|(catalog, entry)| {
                let mut model = catalog.server_model(entry, now);
                model.capabilities = model.capabilities.map(with_ultracode_switch);
                Model {
                    model,
                    runtime: catalog
                        .profile(entry)
                        .and_then(|profile| profile.adapter.claude_code.clone())
                        .unwrap_or_default(),
                    versions: entry.adapter.claude_code.clone().unwrap_or_default(),
                    api_model: None,
                }
            })
            .collect();
        let custom = custom_models(custom);
        // The user's own model wins over a shipped nickname.
        let taken: HashSet<String> = custom
            .iter()
            .map(|entry| entry.slug.to_lowercase())
            .collect();
        for aliases in models
            .iter_mut()
            .filter_map(|entry| entry.model.aliases.as_mut())
        {
            aliases.retain(|alias| !taken.contains(&alias.to_lowercase()));
        }
        for entry in custom {
            if let Some(capabilities) = entry.capabilities
                && !models.iter().any(|known| known.model.slug == entry.slug)
            {
                models.push(Model {
                    model: ServerProviderModel {
                        is_custom: true,
                        capabilities: Some(with_ultracode_switch(capabilities)),
                        ..plain_model(&entry.slug, &entry.name)
                    },
                    runtime: Runtime::default(),
                    versions: Versions::default(),
                    api_model: None,
                });
            }
        }
        Self { models }
    }

    fn find(&self, name: &str) -> Option<&Model> {
        let name = name.trim();
        if name.is_empty() {
            return None;
        }
        self.models
            .iter()
            .find(|entry| entry.model.slug == name)
            .or_else(|| {
                self.models.iter().find(|entry| {
                    entry
                        .model
                        .aliases
                        .iter()
                        .flatten()
                        .any(|alias| alias.to_lowercase() == name.to_lowercase())
                })
            })
    }

    /// The slugs of all models.
    pub fn slugs(&self) -> impl Iterator<Item = &str> {
        self.models.iter().map(|entry| entry.model.slug.as_str())
    }

    /// The slug of the model Claude Code says it used. It reports dated ids the list may not have.
    #[must_use]
    pub fn reported_slug(&self, reported: &str) -> String {
        self.find(reported)
            .or_else(|| self.find(&without(&DATE, reported)))
            .map_or_else(|| reported.to_owned(), |entry| entry.model.slug.clone())
    }

    /// All models, whatever version is installed.
    pub(crate) fn all(&self) -> Vec<ServerProviderModel> {
        self.models
            .iter()
            .map(|entry| entry.model.clone())
            .collect()
    }

    /// The models the installed version knows.
    #[must_use]
    pub fn for_version(&self, installed: Option<&str>) -> Vec<ServerProviderModel> {
        self.models
            .iter()
            .filter(|entry| {
                let versions = &entry.versions;
                match (
                    installed,
                    &versions.min_version,
                    &versions.max_version_exclusive,
                ) {
                    (_, None, None) => true,
                    (None, _, _) => false,
                    (Some(installed), min, max) => {
                        min.as_ref()
                            .is_none_or(|min| version::compare(installed, min).is_ge())
                            && max
                                .as_ref()
                                .is_none_or(|max| version::compare(installed, max).is_lt())
                    }
                }
            })
            .map(|entry| entry.model.clone())
            .collect()
    }

    fn too_new<'a>(
        &'a self,
        installed: Option<&'a str>,
    ) -> impl Iterator<Item = (&'a Model, &'a str)> {
        self.models.iter().filter_map(move |entry| {
            let min = entry.versions.min_version.as_deref()?;
            installed
                .is_none_or(|installed| version::compare(installed, min).is_lt())
                .then_some((entry, min))
        })
    }

    /// Current models the installed version is too old for.
    #[must_use]
    pub fn update_required(
        &self,
        installed: Option<&str>,
    ) -> Vec<ServerProviderUpdateRequiredModel> {
        if installed.is_none() {
            return Vec::new();
        }
        self.too_new(installed)
            .filter(|(entry, _)| entry.model.is_legacy != Some(true))
            .map(|(entry, min_version)| ServerProviderUpdateRequiredModel {
                slug: entry.model.slug.clone(),
                name: entry.model.name.clone(),
                badge: entry.model.badge,
                min_version: min_version.to_owned(),
            })
            .collect()
    }

    /// What to say when the installed version is too old for a model. `latest` is the newest
    /// version this installation can be updated to, when known.
    #[must_use]
    pub fn upgrade_message(&self, installed: Option<&str>, latest: Option<&str>) -> Option<String> {
        let (entry, min) = self
            .too_new(installed)
            .min_by(|(_, left), (_, right)| version::compare(left, right))?;
        let name = &entry.model.name;
        let installed = installed.map_or_else(
            || "the installed version".to_owned(),
            |installed| format!("v{installed}"),
        );
        Some(match latest {
            Some(latest) if version::compare(latest, min).is_lt() => format!(
                "Claude Code {installed} is too old for {name}, which needs v{min} or newer, but the newest version this install can update to is v{latest}. Install Claude Code another way or wait for a newer release."
            ),
            _ => format!(
                "Claude Code {installed} is too old for {name}. Upgrade to v{min} or newer to access it."
            ),
        })
    }

    /// The status check words the upgrade before the newest version of the channel is known.
    pub(crate) fn scope_upgrade_message(
        &self,
        message: &mut Option<String>,
        installed: Option<&str>,
        advisory: Option<&ServerProviderVersionAdvisory>,
    ) {
        if let Some(latest) = advisory.and_then(|advisory| advisory.latest_version.as_deref())
            && message.is_some()
            && *message == self.upgrade_message(installed, None)
        {
            *message = self.upgrade_message(installed, Some(latest));
        }
    }

    /// The models Claude Code lists itself that the shipped list and the user's do not have.
    #[must_use]
    pub fn reported(&self, custom: &[CustomModelSetting], reported: &[ReportedModel]) -> Reported {
        let normal = |id: &str| without_context_window(id).to_lowercase();
        let shipped: HashSet<String> = self
            .models
            .iter()
            .flat_map(|entry| {
                std::iter::once(&entry.model.slug).chain(entry.model.aliases.iter().flatten())
            })
            .map(|id| normal(id))
            .collect();
        let custom: HashSet<String> = custom_models(custom)
            .iter()
            .map(|entry| normal(&entry.slug))
            .collect();
        let mut known: HashSet<String> = shipped.union(&custom).cloned().collect();
        // The target of a family's row can also be listed on its own with a better label.
        let mut labels: HashMap<String, &str> = HashMap::new();
        for row in reported {
            let value = row.value.trim();
            let id = normal(value);
            let label = row.display_name.trim();
            if !is_family(&id) && !label.is_empty() && label != value {
                labels.entry(id).or_insert(label);
            }
        }
        let mut result = Reported::default();
        for row in reported {
            let slug = row.value.trim();
            // `default` points at Claude Code's own default model; it is not a model.
            if slug.is_empty() || slug == "default" {
                continue;
            }
            let value_id = normal(slug);
            let resolved =
                without_context_window(row.resolved_model.as_deref().unwrap_or_default());
            let resolved_id = resolved.to_lowercase();
            let resolves_elsewhere = !resolved_id.is_empty()
                && !shipped.contains(&resolved_id)
                && !shipped.contains(&without_cloud_decoration(&resolved_id));
            // Family rows can come from environment settings even without a gateway.
            let from_gateway = if shipped.contains(&value_id) {
                resolves_elsewhere && (custom.contains(&value_id) || custom.contains(&resolved_id))
            } else {
                custom.contains(&value_id) || !shipped.contains(&resolved_id)
            };
            if from_gateway && !is_family(&value_id) {
                result.has_other_models = true;
            }
            // A model named by ANTHROPIC_DEFAULT_*_MODEL is listed only as its family's row.
            let routed = is_family(&value_id)
                && resolves_elsewhere
                && !shipped.contains(&without(&DATE, &resolved_id));
            let ids: Vec<String> = if routed {
                vec![resolved_id.clone()]
            } else {
                [value_id, resolved_id.clone()]
                    .into_iter()
                    .filter(|id| !id.is_empty())
                    .collect()
            };
            if ids.iter().any(|id| known.contains(id)) {
                continue;
            }
            known.extend(ids);
            let label = row.display_name.trim();
            let (slug, name) = if routed {
                let label = labels.get(&resolved_id).copied();
                (resolved.as_str(), label.unwrap_or(&resolved))
            } else {
                (slug, if label.is_empty() { slug } else { label })
            };
            let efforts = row
                .supported_effort_levels
                .as_deref()
                .filter(|_| row.supports_effort == Some(true))
                .unwrap_or_default();
            result.models.push(ServerProviderModel {
                capabilities: Some(ModelCapabilities {
                    option_descriptors: Some(effort_option(efforts).into_iter().collect()),
                    option_profile_id: None,
                }),
                ..plain_model(slug, name)
            });
        }
        result
    }

    /// Bedrock, Vertex and similar backends do not accept Anthropic's own names. Claude Code's
    /// list names the ids that work there.
    #[must_use]
    pub fn with_routes(&self, reported: &[ReportedModel]) -> Cow<'_, Self> {
        let mut routed = Cow::Borrowed(self);
        for row in reported.iter().filter(|row| row.value != "default") {
            let wire = without_context_window(row.resolved_model.as_deref().unwrap_or(&row.value));
            let own = without_cloud_decoration(&wire);
            if own == wire {
                continue;
            }
            let Some(index) = self.find(&own).and_then(|found| {
                self.models
                    .iter()
                    .position(|entry| std::ptr::eq(entry, found))
            }) else {
                continue;
            };
            if routed.models[index].api_model.is_none() {
                routed.to_mut().models[index].api_model = Some(without_context_window(&row.value));
            }
        }
        routed
    }

    /// What a selection means for Claude Code.
    #[must_use]
    pub fn compile(&self, model: &str, selections: &[ProviderOptionSelection]) -> Selection {
        let entry = self.find(model);
        let capabilities = entry.and_then(|entry| entry.model.capabilities.as_ref());
        let list = descriptors(capabilities);
        let raw_effort = selected_text(selections, "effort").map(str::trim);
        let effort = match entry {
            None => raw_effort
                .filter(|effort| EFFORTS.contains(effort))
                .map(str::to_owned),
            Some(entry) => {
                let effort = choice(list, selections, "effort");
                match effort
                    .as_deref()
                    .and_then(|effort| entry.runtime.effort_map.get(effort))
                {
                    Some(mapped) => mapped.clone(),
                    None => effort,
                }
            }
        };
        let api_model = self.api_model(entry, model, selections);
        let pinned = is_family(&api_model)
            && entry.map_or(model, |entry| entry.model.slug.as_str()) == api_model;
        Selection {
            effort,
            ultrathink: raw_effort.is_some_and(|raw| {
                raw == "ultrathink"
                    && list.iter().any(|descriptor| {
                        matches!(descriptor, ProviderOptionDescriptor::Select(select)
                            if select.prompt_injected_values.iter().flatten().any(|value| value == raw))
                    })
            }),
            thinking: selected_flag(selections, "thinking")
                .filter(|_| entry.is_none() || toggle(list, "thinking").is_some()),
            fast_mode: toggle(list, "fastMode")
                .map(|_| selected_flag(selections, "fastMode").unwrap_or(false)),
            ultracode: flag(list, selections, "ultracode"),
            pinned_alias: pinned.then(|| api_model.clone()),
            context_window: entry.and_then(|entry| {
                entry.runtime.fixed_context_window_tokens.or_else(|| {
                    let window = choice(list, selections, "contextWindow")?;
                    entry.runtime.context_window_tokens.get(&window).copied()
                })
            }),
            api_model,
        }
    }

    fn api_model(
        &self,
        entry: Option<&Model>,
        model: &str,
        selections: &[ProviderOptionSelection],
    ) -> String {
        let Some(entry) = entry else {
            return model.to_owned();
        };
        let slug = entry.api_model.as_ref().unwrap_or(&entry.model.slug);
        let list = descriptors(entry.model.capabilities.as_ref());
        let suffix = entry
            .runtime
            .model_suffixes
            .iter()
            .find_map(|(option, suffixes)| suffixes.get(&choice(list, selections, option)?));
        format!("{slug}{}", suffix.map_or("", String::as_str))
    }

    /// Whether the model lets the user choose an effort.
    #[must_use]
    pub fn has_effort(&self, model: &str) -> bool {
        self.find(model)
            .and_then(|entry| entry.model.capabilities.as_ref())
            .is_some_and(|capabilities| {
                select(options::descriptors(Some(capabilities)), "effort").is_some()
            })
    }
}

/// A list with the user's own models, which all get the switch for Ultracode.
pub(crate) fn with_own_models(
    models: Vec<ServerProviderModel>,
    own: &[CustomModelSetting],
) -> Vec<ServerProviderModel> {
    let none = ModelCapabilities {
        option_descriptors: Some(Vec::new()),
        ..ModelCapabilities::default()
    };
    let mut models = super::with_custom_models(models, own, Some(&none));
    for model in models.iter_mut().filter(|model| model.is_custom) {
        model.capabilities = model.capabilities.take().map(with_ultracode_switch);
    }
    models
}

/// The highest effort one settings file allows. Claude Code lowers every higher one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct EffortCap {
    all: Option<usize>,
    /// By the key of `modelSettings`.
    models: Vec<(String, usize)>,
}

fn effort_rank(level: &str) -> Option<usize> {
    EFFORTS.iter().position(|known| *known == level)
}

impl EffortCap {
    pub(crate) fn read(settings: &serde_json::Map<String, Value>) -> Option<Self> {
        let level = |settings: &serde_json::Map<String, Value>| {
            effort_rank(settings.get("maxEffortLevel")?.as_str()?)
        };
        let models = settings.get("modelSettings").and_then(Value::as_object);
        let cap = Self {
            all: level(settings),
            models: models
                .into_iter()
                .flatten()
                .filter_map(|(model, settings)| {
                    Some((model.clone(), level(settings.as_object()?)?))
                })
                .collect(),
        };
        (cap != Self::default()).then_some(cap)
    }
}

impl ClaudeCatalog {
    /// The model a key of `modelSettings` means. Only a family counts as a nickname; any other
    /// key names the longest slug it contains.
    fn capped_model(&self, key: &str) -> Option<&str> {
        let key = key.trim().to_lowercase();
        let family = key.strip_suffix("[1m]").unwrap_or(&key);
        let mut shipped = self
            .models
            .iter()
            .map(|entry| &entry.model)
            .filter(|model| !model.is_custom);
        if is_family(family) {
            return shipped
                .find(|model| model.aliases.iter().flatten().any(|alias| alias == family))
                .map(|model| model.slug.as_str());
        }
        let mut found: Option<&str> = None;
        for model in shipped.filter(|model| key.contains(&model.slug)) {
            if found.is_none_or(|found| model.slug.len() > found.len()) {
                found = Some(&model.slug);
            }
        }
        found
    }

    /// Says at each effort above what the settings allow what runs instead. The choices stay, so
    /// that a stored one keeps its meaning.
    pub(crate) fn cap_effort(&self, models: &mut [ServerProviderModel], caps: &[EffortCap]) {
        for model in models.iter_mut().filter(|model| !model.is_custom) {
            let cap = caps
                .iter()
                .filter_map(|cap| {
                    let own = cap
                        .models
                        .iter()
                        .filter(|(key, _)| self.capped_model(key) == Some(model.slug.as_str()));
                    own.map(|(_, rank)| *rank).min().or(cap.all)
                })
                // The highest level is no limit.
                .filter(|rank| *rank + 1 < EFFORTS.len())
                .min();
            let (Some(cap), Some(capabilities)) = (cap, &mut model.capabilities) else {
                continue;
            };
            let map = self
                .find(&model.slug)
                .map(|entry| &entry.runtime.effort_map);
            for descriptor in capabilities.option_descriptors.iter_mut().flatten() {
                let ProviderOptionDescriptor::Select(select) = descriptor else {
                    continue;
                };
                if select.id != "effort" {
                    continue;
                }
                let best = select
                    .options
                    .iter()
                    .filter_map(|option| Some((effort_rank(&option.id)?, &option.label)))
                    .filter(|(rank, _)| *rank <= cap)
                    .fold(None, |best: Option<(usize, &String)>, option| {
                        if best.is_none_or(|best| option.0 > best.0) {
                            Some(option)
                        } else {
                            best
                        }
                    });
                let Some((best, label)) = best.map(|(rank, label)| (rank, label.clone())) else {
                    continue;
                };
                for option in &mut select.options {
                    let shown = effort_rank(&option.id);
                    let sent = match map.and_then(|map| map.get(&option.id)) {
                        Some(sent) => sent.as_deref().and_then(effort_rank),
                        None => shown,
                    };
                    let (shown, runs) = (shown.or(sent), sent.or(shown));
                    if shown.is_some_and(|rank| rank > best) && runs.is_some_and(|rank| rank > best)
                    {
                        option.label = format!("{} (capped to {label})", option.label);
                    }
                }
            }
        }
    }
}

fn effort_option(levels: &[String]) -> Option<ProviderOptionDescriptor> {
    if levels.is_empty() {
        return None;
    }
    // `default` is no effort: choosing it sends none and Claude Code picks.
    let mut choices = vec![ProviderOptionChoice {
        id: "default".to_owned(),
        label: "Default".to_owned(),
        description: None,
        is_default: Some(true),
    }];
    choices.extend(levels.iter().map(|level| ProviderOptionChoice {
        id: level.clone(),
        label: effort_label(level).to_owned(),
        description: None,
        is_default: None,
    }));
    Some(ProviderOptionDescriptor::Select(
        SelectProviderOptionDescriptor {
            id: "effort".to_owned(),
            label: "Reasoning".to_owned(),
            description: None,
            r#type: lit::Select,
            options: choices,
            current_value: None,
            prompt_injected_values: None,
            role: None,
        },
    ))
}

/// Whether a project's own Claude settings can change which model a name stands for there. The
/// routes of [`ClaudeCatalog::with_routes`] hold only in folders where they cannot.
#[must_use]
pub fn folder_changes_models(folder: &Path) -> bool {
    ["settings.json", "settings.local.json"].iter().any(|name| {
        let Ok(text) = std::fs::read_to_string(folder.join(".claude").join(name)) else {
            return false;
        };
        let Ok(settings) = serde_json::from_str::<Value>(&text) else {
            return false;
        };
        ["availableModels", "modelOverrides"]
            .iter()
            .any(|key| settings.get(key).is_some())
            || settings["env"].as_object().is_some_and(|env| {
                env.keys().any(|name| {
                    MODEL_VARIABLES
                        .iter()
                        .any(|prefix| name.starts_with(prefix))
                })
            })
    })
}
