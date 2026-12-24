//! What a chat calls the models that work in it (`handoff.ts` of the web app).

use vanish_contracts::{
    ModelSelection, OrchestrationV2Run, OrchestrationV2RunStatus as RunStatus,
    OrchestrationV2TurnItemHandoff, ProviderOptionDescriptor, ProviderOptionSelectionValue,
    SelectProviderOptionDescriptor, SelectProviderOptionDescriptorRole as Role, ServerProvider,
};

use super::data::ChatData;
use super::items::TurnItem;
use crate::ServerConfig;
use crate::composer::{REASONING_IDS, continues, last_begun, provider_label};

/// The protocol's word for the effort an account does not name.
const UNNAMED_EFFORT: &str = "vanish:default";

fn provider<'a>(providers: &'a [ServerProvider], instance: &str) -> Option<&'a ServerProvider> {
    providers
        .iter()
        .find(|provider| provider.instance_id.as_str() == instance)
}

/// The name of a model beside the icon of its account; its id when the account does not list it.
#[must_use]
pub fn model_name(providers: &[ServerProvider], instance: &str, slug: &str) -> String {
    provider(providers, instance)
        .and_then(|provider| {
            let model = provider.models.iter().find(|model| model.slug == slug)?;
            Some(crate::sidebar::model_name(model, provider.driver.as_str()))
        })
        .unwrap_or_else(|| slug.to_owned())
}

/// What a message changed about the model: `GPT-5 → Mini`, `Medium → High`.
#[must_use]
pub fn switch_label(
    providers: &[ServerProvider],
    from: &ModelSelection,
    to: &ModelSelection,
) -> Option<String> {
    let model_changed = from.model != to.model;
    let efforts = effort(providers, from)
        .zip(effort(providers, to))
        .filter(|(before, after)| before.value != after.value);
    if !model_changed && efforts.is_none() {
        return None;
    }
    let (before, after) = efforts.unzip();
    let side = |selection: &ModelSelection, effort: Option<Effort>| {
        let model = model_changed
            .then(|| model_name(providers, selection.instance_id.as_str(), &selection.model));
        let words: Vec<String> = model
            .into_iter()
            .chain(effort.map(|effort| effort.label))
            .collect();
        words.join(" ")
    };
    Some(format!("{} → {}", side(from, before), side(to, after)))
}

/// How hard a model is asked to think, in words.
#[must_use]
pub fn effort_name(providers: &[ServerProvider], selection: &ModelSelection) -> Option<String> {
    effort(providers, selection).map(|effort| effort.label)
}

struct Effort {
    value: String,
    label: String,
}

/// How hard a model is asked to think; one that was not set reads as the model's default.
fn effort(providers: &[ServerProvider], selection: &ModelSelection) -> Option<Effort> {
    let stated = |id: &str| {
        let mut options = selection.options.iter().flat_map(|options| &options.0);
        options
            .find(|option| option.id == id)
            .and_then(|option| match &option.value {
                ProviderOptionSelectionValue::Text(value) => Some(value.clone()),
                ProviderOptionSelectionValue::Flag(_) => None,
            })
    };
    let words = |value: &str| {
        if value == UNNAMED_EFFORT {
            "Default"
        } else {
            value
        }
        .to_owned()
    };
    let model = provider(providers, selection.instance_id.as_str()).and_then(|provider| {
        provider
            .models
            .iter()
            .find(|model| model.slug == selection.model)
    });
    let Some(model) = model else {
        let value = REASONING_IDS.iter().find_map(|id| stated(id))?;
        let label = words(&value);
        return Some(Effort { value, label });
    };
    let descriptors = model
        .capabilities
        .as_ref()?
        .option_descriptors
        .iter()
        .flatten();
    let select = descriptors
        .into_iter()
        .find_map(|descriptor| match descriptor {
            ProviderOptionDescriptor::Select(select) if is_reasoning(select) => Some(select),
            _ => None,
        })?;
    let value = stated(&select.id)
        .or_else(|| select.current_value.clone())
        .or_else(|| {
            let mut options = select.options.iter();
            let default = options.find(|option| option.is_default == Some(true))?;
            Some(default.id.clone())
        })?;
    let named = select.options.iter().find(|option| option.id == value);
    let label = named.map_or_else(|| words(&value), |option| option.label.clone());
    Some(Effort { value, label })
}

fn is_reasoning(select: &SelectProviderOptionDescriptor) -> bool {
    match select.role {
        Some(role) => role == Role::Reasoning,
        None => REASONING_IDS.contains(&select.id.as_str()),
    }
}

/// One side of a handoff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandoffSide {
    /// The program behind the account; empty when the server does not list it.
    pub driver: String,
    /// The model, or the account when nobody knows the model.
    pub name: String,
    /// The account and the model.
    pub hint: String,
}

fn side(providers: &[ServerProvider], instance: &str, model: Option<&str>) -> HandoffSide {
    let provider = provider(providers, instance);
    let account = provider.map_or_else(|| instance.to_owned(), provider_label);
    let model = model.map(|model| model_name(providers, instance, model));
    HandoffSide {
        driver: provider.map_or_else(String::new, |provider| provider.driver.as_str().to_owned()),
        hint: match &model {
            Some(model) => format!("{account} · {model}"),
            None => account.clone(),
        },
        name: model.unwrap_or(account),
    }
}

/// Which models the next message takes the chat from and to, when the model it is sent with cannot
/// go on with the conversation the provider has.
#[must_use]
pub fn pending_handoff(
    data: &ChatData,
    config: &ServerConfig,
    instance: &str,
    model: &str,
) -> Option<(Vec<HandoffSide>, HandoffSide)> {
    if data.rows.is_empty() || continues(data, config, instance) {
        return None;
    }
    let mut runs = data.runs.values().rev();
    let latest = runs.find(|run| run.status != RunStatus::RolledBack)?;
    // A fresh session has nothing handed to it. One of an automation is a conversation of its own.
    let waits = matches!(
        latest.status,
        RunStatus::Preparing | RunStatus::Queued | RunStatus::Starting
    );
    if latest.fresh_context == Some(true) && latest.started_at.is_none() && waits {
        let automation = data.turn_items.values().any(|item| {
            matches!(&**item, TurnItem::UserMessage(message)
                if message.run_id.as_ref() == Some(&latest.id) && message.scheduled_task_id.is_some())
        });
        if !automation {
            return None;
        }
    }
    let from = &last_begun(data)?.model_selection;
    let providers = &config.providers;
    Some((
        vec![side(
            providers,
            from.instance_id.as_str(),
            Some(&from.model),
        )],
        side(providers, instance, Some(model)),
    ))
}

/// Who handed the chat over to whom.
#[must_use]
pub fn handoff_sides(
    providers: &[ServerProvider],
    handoff: &OrchestrationV2TurnItemHandoff,
    runs: &[OrchestrationV2Run],
) -> (Vec<HandoffSide>, HandoffSide) {
    let name = |instance: &str, model: Option<&str>| side(providers, instance, model);
    let run = handoff
        .run_id
        .as_ref()
        .and_then(|id| runs.iter().find(|run| run.id == *id));
    let from = match handoff.from_model_selections.as_deref() {
        Some(models) if !models.is_empty() => models
            .iter()
            .map(|model| name(model.instance_id.as_str(), Some(&model.model)))
            .collect(),
        _ => handoff
            .from_provider_instance_ids
            .iter()
            .map(|instance| {
                let before = runs.iter().filter(|other| {
                    other.provider_instance_id == *instance
                        && run.is_none_or(|run| other.ordinal < run.ordinal)
                });
                let latest = before.max_by_key(|other| other.ordinal);
                let model = latest.map(|run| run.model_selection.model.as_str());
                name(instance.as_str(), model)
            })
            .collect(),
    };
    let target = &handoff.to_provider_instance_id;
    let to = handoff.to_model.as_deref().or_else(|| {
        run.filter(|run| run.provider_instance_id == *target)
            .map(|run| run.model_selection.model.as_str())
    });
    (from, name(target.as_str(), to))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn selection(model: &str, options: &serde_json::Value) -> ModelSelection {
        let selection = json!({ "instanceId": "codex", "model": model, "options": options });
        serde_json::from_value(selection).unwrap()
    }

    #[test]
    fn a_switch_names_only_what_changed() {
        let option = |value: &str| json!([{ "id": "variant", "value": value }]);
        let (default, high) = (option(UNNAMED_EFFORT), option("high"));
        let label = |from: &ModelSelection, to: &ModelSelection| switch_label(&[], from, to);
        assert_eq!(
            label(&selection("a", &default), &selection("a", &high)).as_deref(),
            Some("Default → high"),
        );
        assert_eq!(
            label(&selection("a", &high), &selection("b", &high)).as_deref(),
            Some("a → b"),
        );
        assert_eq!(label(&selection("a", &high), &selection("a", &high)), None);
    }
}
