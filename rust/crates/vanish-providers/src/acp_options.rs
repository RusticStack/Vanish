//! Choices and slash commands reported on the ACP wire.

use serde_json::Value;
use vanish_contracts::{
    BooleanProviderOptionDescriptor, ModelCapabilities, ProviderOptionChoice,
    ProviderOptionDescriptor, SelectProviderOptionDescriptor, SelectProviderOptionDescriptorRole,
    ServerProviderSlashCommand, ServerProviderSlashCommandInput, lit,
};

const MAX_CHOICES: usize = 64;

/// Text of the program, cut to what the app shows.
fn bounded(text: &Value, limit: usize) -> Option<String> {
    let text: String = text.as_str()?.trim().chars().take(limit).collect();
    (!text.is_empty()).then_some(text)
}

/// A select option from the running program, including grouped choices.
pub(crate) fn select(option: &Value) -> Option<SelectProviderOptionDescriptor> {
    let usable = |id: &str| !id.is_empty() && id == id.trim() && id.chars().count() <= 256;
    let id = option["id"].as_str().filter(|id| usable(id))?;
    let current = option["currentValue"].as_str();
    let listed =
        option["options"]
            .as_array()?
            .iter()
            .flat_map(|entry| match entry["options"].as_array() {
                Some(group) => group.iter().collect(),
                None => vec![entry],
            });
    let mut options: Vec<ProviderOptionChoice> = Vec::new();
    for entry in listed {
        let Some(value) = entry["value"].as_str().filter(|value| usable(value)) else {
            continue;
        };
        if options.iter().any(|known| known.id == value)
            || (options.len() >= MAX_CHOICES && current != Some(value))
        {
            continue;
        }
        options.push(ProviderOptionChoice {
            id: value.to_owned(),
            label: bounded(&entry["name"], 256).unwrap_or_else(|| value.to_owned()),
            description: bounded(&entry["description"], 1024),
            is_default: None,
        });
    }
    if options.is_empty() {
        return None;
    }
    Some(SelectProviderOptionDescriptor {
        id: id.to_owned(),
        label: bounded(&option["name"], 256).unwrap_or_else(|| id.to_owned()),
        description: bounded(&option["description"], 1024),
        r#type: lit::Select,
        current_value: current
            .filter(|value| options.iter().any(|known| known.id == *value))
            .map(str::to_owned),
        options,
        prompt_injected_values: None,
        role: matches!(
            option["category"].as_str(),
            Some("thought_level" | "thinking" | "reasoning_effort" | "effort")
        )
        .then_some(SelectProviderOptionDescriptorRole::Reasoning),
    })
}

/// Only choices the app can represent. Session-specific picks must not
/// replace the defaults a fresh chat reported.
pub(crate) fn model_choices(
    options: &Value,
    prior: Option<&ModelCapabilities>,
    in_chat: bool,
) -> ModelCapabilities {
    let known = crate::models::options::descriptors(prior);
    let mut ids = std::collections::HashSet::new();
    let choices = options
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|option| {
            let id = option["id"].as_str()?;
            if id.trim().is_empty()
                || id.trim() != id
                || id.chars().count() > 256
                || matches!(id, "model" | "mode" | "_vanish/session-mode")
                || matches!(option["category"].as_str(), Some("model" | "mode"))
                || !ids.insert(id)
            {
                return None;
            }
            match option["type"].as_str()? {
                "select" => {
                    let mut choice = select(option)?;
                    if in_chat {
                        choice.current_value = crate::models::options::select(known, id)
                            .and_then(|previous| previous.current_value.clone())
                            .filter(|value| choice.options.iter().any(|o| o.id == *value));
                    }
                    Some(ProviderOptionDescriptor::Select(choice))
                }
                "boolean" => {
                    let current_value = if in_chat {
                        crate::models::options::toggle(known, id)
                            .and_then(|previous| previous.current_value)
                    } else {
                        option["currentValue"].as_bool()
                    };
                    Some(ProviderOptionDescriptor::Boolean(
                        BooleanProviderOptionDescriptor {
                            id: id.to_owned(),
                            label: bounded(&option["name"], 256).unwrap_or_else(|| id.to_owned()),
                            description: bounded(&option["description"], 1024),
                            r#type: lit::Boolean,
                            current_value,
                            role: None,
                        },
                    ))
                }
                _ => None,
            }
        })
        .collect();
    ModelCapabilities {
        option_descriptors: Some(choices),
    }
}

pub(crate) fn commands(list: &Value) -> Vec<ServerProviderSlashCommand> {
    commands_except_skills(list, |_| false)
}

pub(crate) fn commands_except_skills(
    list: &Value,
    mut is_skill: impl FnMut(&Value) -> bool,
) -> Vec<ServerProviderSlashCommand> {
    let mut commands: Vec<ServerProviderSlashCommand> = Vec::new();
    for command in list.as_array().into_iter().flatten() {
        let Some(name) = command["name"]
            .as_str()
            .filter(|name| !name.trim().is_empty())
        else {
            continue;
        };
        if is_skill(command) || commands.iter().any(|known| known.name == name) {
            continue;
        }
        let text = |value: &Value| {
            value
                .as_str()
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
        };
        commands.push(ServerProviderSlashCommand {
            name: name.to_owned(),
            description: text(&command["description"]),
            input: text(&command["input"]["hint"])
                .map(|hint| ServerProviderSlashCommandInput { hint }),
        });
    }
    commands
}
