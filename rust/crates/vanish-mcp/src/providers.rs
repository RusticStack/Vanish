//! Which account and model a new chat runs on, and what an agent is told about them.

use std::collections::HashSet;

use vanish_contracts::{
    ModelFavorite, ModelSelection, OrchestrationV2ThreadShell as Shell,
    OrchestratorMcpCapabilitiesInput, OrchestratorMcpCapabilitiesResult,
    OrchestratorMcpCapabilitiesResultFeatures, OrchestratorMcpFailureCode as Code,
    OrchestratorMcpModelOption, OrchestratorMcpProviderCapability,
    OrchestratorMcpProviderCapabilityModelsItem, OrchestratorMcpTarget, ProviderInstanceId,
    ProviderOptionDescriptor, ProviderOptionSelection, ProviderOptionSelectionValue as OptionValue,
    ProviderOptionSelections, RuntimeMode, ServerProvider, ServerProviderAuthStatus as AuthStatus,
    ServerProviderAvailability, ServerProviderModel, ServerProviderState, ServerSettings,
    ServerSettingsFullWireProviderModelPreferencesValue as ProviderModelPreferences, lit,
};
use vanish_core::threads::instance_enabled;

use crate::caller::Call;
use crate::error::Failure;
use crate::host::Fresh;
use crate::modes::refuse_agent_mode;
use crate::text::fold;

/// Few models: all current ones are told.
const FULL_CATALOGS: [&str; 2] = ["codex", "claudeAgent"];
const LISTED_MODELS: usize = 8;
const MAX_BATCH: f64 = 20.0;

pub(crate) struct Target {
    pub selection: ModelSelection,
    pub modes: Vec<RuntimeMode>,
}

impl Target {
    pub fn program(&self) -> Option<(&ProviderInstanceId, &[RuntimeMode])> {
        Some((&self.selection.instance_id, &self.modes))
    }
}

fn descriptor_id(descriptor: &ProviderOptionDescriptor) -> &str {
    match descriptor {
        ProviderOptionDescriptor::Select(select) => &select.id,
        ProviderOptionDescriptor::Boolean(boolean) => &boolean.id,
    }
}

fn descriptors(model: Option<&ServerProviderModel>) -> Option<&[ProviderOptionDescriptor]> {
    model?.capabilities.as_ref()?.option_descriptors.as_deref()
}

/// The options of every model of an account.
pub(crate) fn all_descriptors(provider: &ServerProvider) -> Vec<ProviderOptionDescriptor> {
    provider
        .models
        .iter()
        .flat_map(|model| descriptors(Some(model)).unwrap_or_default())
        .cloned()
        .collect()
}

pub(crate) fn selections(selection: &ModelSelection) -> &[ProviderOptionSelection] {
    selection.options.as_ref().map_or(&[], |options| &options.0)
}

/// The models the user did not hide, in the user's order.
fn visible<'p>(
    provider: &'p ServerProvider,
    preferences: Option<&ProviderModelPreferences>,
) -> Vec<&'p ServerProviderModel> {
    let hidden = preferences.map_or(&[][..], |preferences| &preferences.hidden_models);
    let order = preferences.map_or(&[][..], |preferences| &preferences.model_order);
    let mut models: Vec<&ServerProviderModel> = provider
        .models
        .iter()
        .filter(|model| model.is_custom || !hidden.contains(&model.slug))
        .collect();
    models.sort_by_key(|model| {
        order
            .iter()
            .position(|slug| *slug == model.slug)
            .unwrap_or(order.len())
    });
    models
}

fn preferences<'s>(
    settings: &'s ServerSettings,
    instance: &ProviderInstanceId,
) -> Option<&'s ProviderModelPreferences> {
    settings.provider_model_preferences.as_ref()?.get(instance)
}

fn favorite_slug<'f>(provider: &'f ServerProvider, favorite: &'f ModelFavorite) -> &'f str {
    let models = &provider.models;
    models
        .iter()
        .find(|model| model.slug == favorite.model)
        .or_else(|| {
            models.iter().find(|model| {
                model
                    .aliases
                    .iter()
                    .flatten()
                    .any(|alias| *alias == favorite.model)
            })
        })
        .map_or(&favorite.model, |model| &model.slug)
}

fn favorites<'s>(settings: &'s ServerSettings, provider: &'s ServerProvider) -> HashSet<&'s str> {
    settings
        .favorites
        .iter()
        .flatten()
        .filter(|favorite| favorite.provider == provider.instance_id)
        .map(|favorite| favorite_slug(provider, favorite))
        .collect()
}

/// The models to tell, and how many are left out. A whole word of the search that names the
/// provider picks it; the others must be in the model's name.
fn listed<'p>(
    provider: &'p ServerProvider,
    preferences: Option<&ProviderModelPreferences>,
    terms: &[&str],
    pinned: impl Fn(&ServerProviderModel) -> bool,
) -> (Vec<&'p ServerProviderModel>, usize) {
    let models = visible(provider, preferences);
    let name = fold(&format!(
        "{} {} {}",
        provider.instance_id,
        provider.driver,
        provider.display_name.as_deref().unwrap_or_default()
    ));
    let words: HashSet<&str> = name
        .split_whitespace()
        .chain(name.split(|c: char| !c.is_alphanumeric()))
        .collect();
    let text = |model: &ServerProviderModel| {
        fold(&format!(
            "{} {} {}",
            model.slug,
            model.name,
            model.sub_provider.as_deref().unwrap_or_default()
        ))
    };
    let terms: Vec<&str> = terms
        .iter()
        .copied()
        .filter(|term| {
            !words.contains(term)
                && (!name.contains(term) || models.iter().any(|model| text(model).contains(term)))
        })
        .collect();
    if !terms.is_empty() {
        let mut found = models;
        found.retain(|model| {
            let text = text(model);
            terms.iter().all(|term| text.contains(term))
        });
        let omitted = found.len().saturating_sub(LISTED_MODELS);
        found.truncate(LISTED_MODELS);
        return (found, omitted);
    }
    let limit = if FULL_CATALOGS.contains(&provider.driver.as_str()) {
        usize::MAX
    } else {
        LISTED_MODELS
    };
    let all = models.len();
    let mut current = 0;
    let shown: Vec<&ServerProviderModel> = models
        .into_iter()
        .filter(|model| {
            let counts = model.is_legacy != Some(true);
            current += usize::from(counts);
            (counts && current <= limit) || pinned(model)
        })
        .collect();
    let omitted = all - shown.len();
    (shown, omitted)
}

fn advertised<'p>(provider: &'p ServerProvider, model: &str) -> Option<&'p ServerProviderModel> {
    provider
        .models
        .iter()
        .find(|candidate| candidate.slug == model)
        .or_else(|| {
            provider.models.iter().find(|candidate| {
                candidate
                    .aliases
                    .iter()
                    .flatten()
                    .any(|alias| alias.eq_ignore_ascii_case(model))
            })
        })
}

/// Slugs to try instead: those that end the same, else some.
fn hint(models: &[ServerProviderModel], wanted: &str) -> String {
    let last = |slug: &str| slug.rsplit('/').next().unwrap_or(slug).to_lowercase();
    let wanted = last(wanted);
    let close: Vec<&str> = models
        .iter()
        .filter(|model| last(&model.slug) == wanted)
        .take(LISTED_MODELS)
        .map(|model| model.slug.as_str())
        .collect();
    if !close.is_empty() {
        return format!("Did you mean {}?", close.join(", "));
    }
    let mut sorted: Vec<&ServerProviderModel> = models.iter().collect();
    sorted.sort_by_key(|model| model.is_legacy == Some(true));
    let names: Vec<&str> = sorted
        .iter()
        .take(LISTED_MODELS)
        .map(|model| model.slug.as_str())
        .collect();
    let more = match models.len() - names.len() {
        0 => String::new(),
        more => format!(" and {more} more; orchestrator_capabilities with search finds them"),
    };
    format!("Advertised models: {}{more}.", names.join(", "))
}

pub(crate) fn require_advertised(provider: &ServerProvider, model: &str) -> Result<(), Failure> {
    // A program that lists no models takes any.
    if provider.models.is_empty() || advertised(provider, model).is_some() {
        return Ok(());
    }
    let with_v = |version: &str| {
        if version.starts_with('v') {
            version.to_owned()
        } else {
            format!("v{version}")
        }
    };
    let update = provider
        .update_required_models
        .iter()
        .flatten()
        .find(|candidate| candidate.slug == model);
    let instance = &provider.instance_id;
    let message = match update {
        None => format!(
            "Model {model} is not advertised by provider {instance}. {}",
            hint(&provider.models, model)
        ),
        Some(update) => {
            let installed = provider
                .installed_version
                .as_ref()
                .and_then(Option::as_ref)
                .or(provider.version.as_ref());
            format!(
                "Model {model} needs provider {instance} at {} or newer, but the detected CLI is {}. Ask the user to update it or point the provider's binary path at a newer install.",
                with_v(&update.min_version),
                installed.map_or_else(
                    || "an unknown version".to_owned(),
                    |version| with_v(version)
                ),
            )
        }
    };
    Err(Failure::new(Code::ModelUnavailable, message))
}

/// Why an account cannot run a chat now.
pub(crate) fn constraints(provider: &ServerProvider, runs: bool, enabled: bool) -> Vec<String> {
    let mut found = Vec::new();
    if !runs {
        found.push("No V2 provider adapter is registered.".to_owned());
    }
    if provider.availability == Some(ServerProviderAvailability::Unavailable) {
        found.push(
            provider
                .unavailable_reason
                .clone()
                .unwrap_or_else(|| "Provider driver is unavailable.".to_owned()),
        );
    }
    if !enabled {
        found.push("Provider instance is disabled.".to_owned());
        // What a disabled one says about its install and sign-in was never looked at.
        return found;
    }
    if !provider.installed {
        found.push("Provider executable is not installed.".to_owned());
    }
    if matches!(
        provider.status,
        ServerProviderState::Error | ServerProviderState::Disabled
    ) {
        found.push(
            provider
                .message
                .clone()
                .unwrap_or_else(|| format!("Provider status is {}.", provider.status)),
        );
    }
    if provider.auth.status == AuthStatus::Unauthenticated {
        found.push("Provider is not authenticated.".to_owned());
    }
    found
}

/// Stored options may hold some the model no longer has.
fn known(
    options: &[ProviderOptionSelection],
    descriptors: Option<&[ProviderOptionDescriptor]>,
) -> Vec<ProviderOptionSelection> {
    options
        .iter()
        .filter(|option| {
            descriptors.is_none_or(|all| all.iter().any(|known| descriptor_id(known) == option.id))
        })
        .cloned()
        .collect()
}

/// `effort: ultracode` was an effort of its own once.
fn with_ultracode(
    descriptors: Option<&[ProviderOptionDescriptor]>,
    mut options: Vec<ProviderOptionSelection>,
) -> Vec<ProviderOptionSelection> {
    let has_flag = descriptors.is_some_and(|all| {
        all.iter().any(|descriptor| {
            matches!(descriptor, ProviderOptionDescriptor::Boolean(flag) if flag.id == "ultracode")
        })
    });
    let old = OptionValue::Text("ultracode".to_owned());
    let Some(effort) = options
        .iter_mut()
        .find(|option| option.id == "effort" && option.value == old)
        .filter(|_| has_flag)
    else {
        return options;
    };
    effort.value = OptionValue::Text("xhigh".to_owned());
    if !options.iter().any(|option| option.id == "ultracode") {
        options.push(ProviderOptionSelection {
            id: "ultracode".to_owned(),
            value: OptionValue::Flag(true),
        });
    }
    options
}

fn problems(
    options: &[ProviderOptionSelection],
    descriptors: Option<&[ProviderOptionDescriptor]>,
) -> Vec<String> {
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    for option in options {
        let id = &option.id;
        if !seen.insert(id) {
            found.push(format!("Option {id} was specified more than once."));
            continue;
        }
        let Some(all) = descriptors else {
            continue;
        };
        let names = |names: Vec<&str>| names.join(", ");
        match all
            .iter()
            .find(|descriptor| descriptor_id(descriptor) == id)
        {
            None => {
                let known = names(all.iter().map(descriptor_id).collect());
                let known = if known.is_empty() { "none" } else { &known };
                found.push(format!("Unknown option {id}; supported options: {known}."));
            }
            Some(ProviderOptionDescriptor::Boolean(_)) => {
                if !matches!(option.value, OptionValue::Flag(_)) {
                    found.push(format!("Option {id} expects a boolean value."));
                }
            }
            Some(ProviderOptionDescriptor::Select(select)) => {
                let fits = matches!(&option.value, OptionValue::Text(value)
                    if select.options.iter().any(|choice| choice.id == *value));
                if !fits {
                    let choices = select.options.iter().map(|choice| choice.id.as_str());
                    found.push(format!(
                        "Option {id} must be one of: {}.",
                        names(choices.collect())
                    ));
                }
            }
        }
    }
    found
}

/// The asked options as the model takes them.
pub(crate) fn check_options(
    provider: &ServerProvider,
    model: &str,
    options: Option<&[ProviderOptionSelection]>,
) -> Result<Option<Vec<ProviderOptionSelection>>, Failure> {
    let Some(options) = options else {
        return Ok(None);
    };
    let descriptors = descriptors(advertised(provider, model));
    let options = with_ultracode(descriptors, options.to_vec());
    let problems = problems(&options, descriptors);
    if problems.is_empty() {
        return Ok(Some(options));
    }
    Err(Failure::invalid(format!(
        "Model {model} on provider {} rejected options: {}",
        provider.instance_id,
        problems.join(" ")
    )))
}

/// Antigravity's own names end with how hard to think: `gemini-3.8-flash-high`.
fn with_thinking(
    provider: &ServerProvider,
    model: &str,
) -> Option<(String, ProviderOptionSelection)> {
    if provider.driver.as_str() != "antigravity" || advertised(provider, model).is_some() {
        return None;
    }
    let (family, level) = model.rsplit_once('-')?;
    let found = provider.models.iter().find(|model| model.slug == family);
    descriptors(found)?
        .iter()
        .find_map(|descriptor| match descriptor {
            ProviderOptionDescriptor::Select(select)
                if select.role.is_some_and(|role| role.as_str() == "reasoning")
                    && select.options.iter().any(|choice| choice.id == level) =>
            {
                let thinking = ProviderOptionSelection {
                    id: select.id.clone(),
                    value: OptionValue::Text(level.to_owned()),
                };
                Some((family.to_owned(), thinking))
            }
            _ => None,
        })
}

fn model_option(descriptor: &ProviderOptionDescriptor) -> OrchestratorMcpModelOption {
    match descriptor {
        ProviderOptionDescriptor::Boolean(flag) => OrchestratorMcpModelOption {
            id: flag.id.clone(),
            values: vec![OptionValue::Flag(false), OptionValue::Flag(true)],
            default: flag.current_value.map(OptionValue::Flag),
        },
        ProviderOptionDescriptor::Select(select) => OrchestratorMcpModelOption {
            id: select.id.clone(),
            values: select
                .options
                .iter()
                .map(|choice| OptionValue::Text(choice.id.clone()))
                .collect(),
            default: select
                .current_value
                .clone()
                .filter(|value| !value.is_empty())
                .or_else(|| {
                    let preset = select
                        .options
                        .iter()
                        .find(|choice| choice.is_default == Some(true));
                    preset.map(|choice| choice.id.clone())
                })
                .map(OptionValue::Text),
        },
    }
}

/// The checks a repeated call skips: it starts nothing, so nothing may refuse it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Asked {
    Now,
    Again,
}

impl Call<'_> {
    /// The folder whose own configuration may add models.
    pub async fn folder(&self, parent: &Shell) -> Result<Option<String>, Failure> {
        if parent.worktree_path.is_some() {
            return Ok(parent.worktree_path.clone());
        }
        let project = self.find_project(&parent.project_id).await?;
        Ok(project.map(|project| project.workspace_root))
    }

    /// The account and model for a chat `parent` starts. An account that is said to be broken is
    /// looked at once more before the call is refused.
    pub async fn resolve_target(
        &self,
        parent: &Shell,
        target: Option<&OrchestratorMcpTarget>,
        asked: Asked,
    ) -> Result<Target, Failure> {
        let folder = self.folder(parent).await?;
        let folder = folder.as_deref();
        let host = &self.mcp.host;
        let providers = host.providers(folder, Fresh::Known).await;
        let first = self.pick(&providers, parent, target, asked);
        let instance = target
            .and_then(|target| target.provider_instance_id.as_ref())
            .or_else(|| {
                target
                    .is_none_or(|target| target.driver_kind.is_none())
                    .then_some(&parent.model_selection.instance_id)
            });
        match (first, instance) {
            (Err(error), Some(instance))
                if matches!(
                    error.code,
                    Code::ProviderUnavailable | Code::ModelUnavailable
                ) =>
            {
                let again = [instance.clone()];
                let providers = host.providers(folder, Fresh::Of(&again)).await;
                self.pick(&providers, parent, target, asked)
            }
            (result, _) => result,
        }
    }

    fn pick(
        &self,
        providers: &[ServerProvider],
        parent: &Shell,
        target: Option<&OrchestratorMcpTarget>,
        asked: Asked,
    ) -> Result<Target, Failure> {
        let unavailable = |message| Failure::new(Code::ProviderUnavailable, message);
        let settings = self.env().settings.settings();
        let host = &self.mcp.host;
        let inherited = &parent.model_selection;
        let reasons = |provider: &ServerProvider| {
            constraints(
                provider,
                host.driver(&provider.instance_id).is_some(),
                provider.enabled,
            )
        };
        let driver = target.and_then(|target| target.driver_kind.as_ref());
        let instance = match (
            target.and_then(|target| target.provider_instance_id.as_ref()),
            driver,
        ) {
            (Some(instance), _) => instance.clone(),
            (None, None) => inherited.instance_id.clone(),
            (None, Some(driver)) => {
                let mut candidates: Vec<&ServerProvider> = providers
                    .iter()
                    .filter(|provider| {
                        provider.driver == *driver && host.driver(&provider.instance_id).is_some()
                    })
                    .collect();
                if candidates.is_empty() {
                    return Err(unavailable(format!(
                        "No V2 provider adapter is registered for driver {driver}."
                    )));
                }
                candidates.retain(|provider| reasons(provider).is_empty());
                candidates.sort_by_key(|provider| provider.instance_id != inherited.instance_id);
                let found = candidates.iter().find(|provider| {
                    asked == Asked::Again
                        || instance_enabled(
                            &settings,
                            Some(&parent.project_id),
                            &provider.instance_id,
                        )
                });
                let Some(found) = found else {
                    return Err(unavailable(if candidates.is_empty() {
                        format!("No available V2 provider instance for driver {driver}.")
                    } else {
                        format!("No instance of driver {driver} is enabled for this project.")
                    }));
                };
                found.instance_id.clone()
            }
        };
        let Some(provider) = providers
            .iter()
            .find(|provider| provider.instance_id == instance)
        else {
            return Err(unavailable(format!(
                "Provider instance {instance} is not registered."
            )));
        };
        if let Some(driver) = driver.filter(|driver| **driver != provider.driver) {
            return Err(Failure::invalid(format!(
                "Provider instance {instance} uses driver {}, not {driver}.",
                provider.driver
            )));
        }
        let reasons = reasons(provider);
        if !reasons.is_empty() {
            return Err(unavailable(format!(
                "Provider {instance} cannot run a child task: {}",
                reasons.join(" ")
            )));
        }
        let same_instance = instance == inherited.instance_id;
        let asked_model = target.and_then(|target| target.model.as_deref());
        let thinking = asked_model.and_then(|model| with_thinking(provider, model));
        let model = match (&thinking, asked_model) {
            (Some((family, _)), _) => Some(family.clone()),
            (None, Some(model)) => Some(model.to_owned()),
            (None, None) if same_instance => Some(inherited.model.clone()),
            (None, None) => default_model(&settings, provider),
        };
        let Some(model) = model else {
            return Err(Failure::new(
                Code::ModelUnavailable,
                format!("Provider {instance} has no model available for inheritance."),
            ));
        };
        if asked_model.is_some() {
            require_advertised(provider, &model)?;
        }
        let known_model = advertised(provider, &model);
        let descriptors = descriptors(known_model);
        let options = target
            .and_then(|target| target.options.as_ref())
            .map(|options| options.0.as_slice());
        let picked = match (check_options(provider, &model, options), asked) {
            (Err(_), Asked::Again) => None,
            (result, _) => result?,
        };
        if asked == Asked::Now {
            refuse_agent_mode(
                parent.runtime_mode,
                picked.as_deref().unwrap_or_default(),
                descriptors.unwrap_or_default(),
                if same_instance {
                    selections(inherited)
                } else {
                    &[]
                },
            )?;
        }
        let slug = |model: &str| {
            advertised(provider, model).map_or_else(|| model.to_owned(), |known| known.slug.clone())
        };
        let inherits =
            same_instance && inherited.options.is_some() && slug(&model) == slug(&inherited.model);
        let mut options = inherits.then(|| {
            known(
                &with_ultracode(descriptors, selections(inherited).to_vec()),
                descriptors,
            )
        });
        if picked.is_some() || thinking.is_some() {
            // An empty list means: none of the parent's either.
            let cleared = picked.as_ref().is_some_and(Vec::is_empty);
            let mut merged = options.filter(|_| !cleared).unwrap_or_default();
            let thinking = thinking.map(|(_, thinking)| thinking).filter(|_| !cleared);
            for option in thinking.into_iter().chain(picked.unwrap_or_default()) {
                match merged.iter_mut().find(|known| known.id == option.id) {
                    Some(known) => *known = option,
                    None => merged.push(option),
                }
            }
            options = Some(merged);
        }
        Ok(Target {
            selection: ModelSelection {
                instance_id: instance,
                model,
                options: options.map(ProviderOptionSelections),
            },
            modes: provider.supported_runtime_modes.clone().unwrap_or_default(),
        })
    }

    pub async fn capabilities(
        &self,
        input: OrchestratorMcpCapabilitiesInput,
    ) -> Result<OrchestratorMcpCapabilitiesResult, Failure> {
        let caller = self.reads().await?;
        let parent = caller.chat();
        let folder = match parent {
            Some(parent) => self.folder(parent).await?,
            None => None,
        };
        let folder = folder.as_deref();
        let settings = self.env().settings.settings();
        let host = &self.mcp.host;
        let enabled = |provider: &ServerProvider| {
            instance_enabled(&settings, caller.project_id(), &provider.instance_id)
        };
        let mut providers = if input.refresh == Some(true) {
            host.providers(folder, Fresh::All).await
        } else {
            host.providers(folder, Fresh::Known).await
        };
        if input.refresh != Some(true) {
            // Nobody else looks at an account again while no window is open.
            let broken: Vec<ProviderInstanceId> = providers
                .iter()
                .filter(|provider| {
                    provider.enabled
                        && provider.installed
                        && (provider.status == ServerProviderState::Error
                            || provider.auth.status == AuthStatus::Unauthenticated)
                        && enabled(provider)
                        && host.driver(&provider.instance_id).is_some()
                })
                .map(|provider| provider.instance_id.clone())
                .collect();
            if !broken.is_empty() {
                providers = host.providers(folder, Fresh::Of(&broken)).await;
            }
        }
        let inherited = parent.map(|parent| &parent.model_selection);
        let search = fold(input.search.as_deref().unwrap_or_default());
        let terms: Vec<&str> = search.split_whitespace().collect();
        let own_model = |own: &ModelSelection| {
            providers
                .iter()
                .find(|provider| provider.instance_id == own.instance_id)
                .and_then(|provider| provider.models.iter().find(|model| model.slug == own.model))
        };
        Ok(OrchestratorMcpCapabilitiesResult {
            parent_thread_id: parent.map(|parent| parent.id.clone()),
            inherited_provider_instance_id: inherited.map(|own| own.instance_id.clone()),
            inherited_model: inherited.map(|own| own.model.clone()),
            inherited_options: inherited
                .map(|own| known(selections(own), descriptors(own_model(own)))),
            runtime_mode: caller.runtime_mode,
            interaction_mode: caller.interaction_mode,
            providers: providers
                .iter()
                .map(|provider| {
                    let reasons = constraints(
                        provider,
                        host.driver(&provider.instance_id).is_some(),
                        provider.enabled && enabled(provider),
                    );
                    capability(&settings, provider, inherited, &terms, reasons)
                })
                .collect(),
            features: OrchestratorMcpCapabilitiesResultFeatures {
                app_owned_subagents: true,
                async_polling: true,
                cancellation: true,
                batch_thread_creation: true,
                thread_management: true,
                incremental_thread_read: true,
                scheduled_tasks: true,
                max_batch_threads: MAX_BATCH,
            },
        })
    }
}

/// The user's first starred model of the account, else the first visible one, else any.
fn default_model(settings: &ServerSettings, provider: &ServerProvider) -> Option<String> {
    let starred = favorites(settings, provider);
    let models = visible(provider, preferences(settings, &provider.instance_id));
    models
        .iter()
        .find(|model| starred.contains(model.slug.as_str()))
        .or(models.first())
        .copied()
        .or(provider.models.first())
        .map(|model| model.slug.clone())
}

fn capability(
    settings: &ServerSettings,
    provider: &ServerProvider,
    inherited: Option<&ModelSelection>,
    terms: &[&str],
    constraints: Vec<String>,
) -> OrchestratorMcpProviderCapability {
    let starred = favorites(settings, provider);
    let own = inherited.filter(|own| own.instance_id == provider.instance_id);
    let preferences = preferences(settings, &provider.instance_id);
    let (models, omitted) = listed(provider, preferences, terms, |model| {
        model.is_custom
            || own.is_some_and(|own| own.model == model.slug)
            || starred.contains(model.slug.as_str())
    });
    let can_run = constraints.is_empty();
    OrchestratorMcpProviderCapability {
        provider_instance_id: provider.instance_id.clone(),
        driver_kind: provider.driver.clone(),
        display_name: provider.display_name.clone(),
        models: models
            .into_iter()
            .map(|model| {
                let options = descriptors(Some(model)).unwrap_or_default();
                OrchestratorMcpProviderCapabilityModelsItem {
                    id: model.slug.clone(),
                    label: (model.name.to_lowercase() != model.slug.to_lowercase())
                        .then(|| model.name.clone()),
                    options: (!options.is_empty())
                        .then(|| options.iter().map(model_option).collect()),
                    favorite: starred.contains(model.slug.as_str()).then_some(lit::True),
                }
            })
            .collect(),
        omitted_models: (omitted > 0).then_some(omitted as u64),
        runtime_modes: provider
            .supported_runtime_modes
            .clone()
            .filter(|modes| !modes.is_empty()),
        can_run_child_task: can_run,
        can_run_cross_provider_child_task: can_run,
        constraints,
    }
}
