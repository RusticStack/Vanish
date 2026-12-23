//! The model list, shaped as clients already read it.

use serde::Serialize;

use crate::protocol as p;

/// Slugs that become the default when listed, best first. Otherwise Codex's default stays.
const PREFERRED_DEFAULT_MODELS: [&str; 4] = [
    "gpt-6.3-astra",
    "gpt-6-astra",
    "gpt-5.6-sol",
    "gpt-5.6-terra",
];
const REASONING_EFFORT: &str = "reasoningEffort";
const SERVICE_TIER: &str = "serviceTier";
const CYBER_ACCESS: &str = "cyberAccessProgram";
const STANDARD_TIER: &str = "default";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Model {
    pub slug: String,
    pub name: String,
    pub is_custom: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_default: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub supports_audio_input: bool,
    pub capabilities: Capabilities,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    pub option_descriptors: Vec<OptionDescriptor>,
}

/// One setting of a model the user can choose from a list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OptionDescriptor {
    pub id: &'static str,
    pub label: &'static str,
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub options: Vec<Choice>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_value: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Choice {
    pub id: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_default: bool,
}

/// What the user's Codex config says about the choices.
#[derive(Debug, Default)]
pub(crate) struct Configured {
    pub(crate) service_tier: Option<String>,
    /// `daybreak` of the config; `None` when the config could not be read.
    pub(crate) daybreak: Option<bool>,
    /// The sign-in cannot use Cyber Access programs.
    pub(crate) no_cyber_access: bool,
}

/// The reasoning effort a family starts at when it differs from what the list says.
pub(crate) fn effort_override(model: &str) -> Option<&'static str> {
    (family(model) == "gpt-6-astra").then_some("medium")
}

fn family(slug: &str) -> &str {
    match slug.strip_prefix("openai.") {
        Some(rest) if rest.starts_with("gpt-") => rest,
        _ => slug,
    }
}

fn effort_label(effort: &str) -> &str {
    match effort {
        "none" => "None",
        "minimal" => "Minimal",
        "low" => "Low",
        "medium" => "Medium",
        "high" => "High",
        "xhigh" => "Extra High",
        "max" => "Max",
        "ultra" => "Ultra",
        "persistent" => "Persistent",
        other => other,
    }
}

fn select(
    id: &'static str,
    label: &'static str,
    options: Vec<Choice>,
    current_value: Option<String>,
) -> OptionDescriptor {
    OptionDescriptor {
        id,
        label,
        kind: "select",
        options,
        current_value,
    }
}

fn choice(id: &str, label: &str, description: Option<&str>, current: Option<&str>) -> Choice {
    Choice {
        id: id.to_owned(),
        label: label.to_owned(),
        description: description.filter(|d| !d.is_empty()).map(str::to_owned),
        is_default: current == Some(id),
    }
}

fn reasoning(model: &p::Model) -> Option<OptionDescriptor> {
    let default = effort_override(&model.model).unwrap_or(&model.default_reasoning_effort);
    let options: Vec<Choice> = model
        .supported_reasoning_efforts
        .iter()
        .map(|option| {
            let effort = &option.reasoning_effort;
            choice(effort, effort_label(effort), None, Some(default))
        })
        .collect();
    let current = options.iter().find(|o| o.is_default).map(|o| o.id.clone());
    (!options.is_empty()).then(|| select(REASONING_EFFORT, "Reasoning", options, current))
}

fn service_tiers(model: &p::Model) -> Option<OptionDescriptor> {
    let tiers: Vec<(&str, &str, &str)> = match &model.service_tiers {
        tiers if !tiers.is_empty() => tiers
            .iter()
            .map(|tier| (&*tier.id, &*tier.name, &*tier.description))
            .collect(),
        _ => model
            .additional_speed_tiers
            .iter()
            .map(|id| {
                let name = if id == "fast" { "Fast" } else { id };
                (id.as_str(), name, "")
            })
            .collect(),
    };
    if tiers.is_empty() {
        return None;
    }
    let default = model
        .default_service_tier
        .as_deref()
        .filter(|default| tiers.iter().any(|(id, ..)| id == default))
        .unwrap_or(STANDARD_TIER);
    let mut options = vec![choice(STANDARD_TIER, "Standard", None, Some(default))];
    options.extend(tiers.into_iter().map(|(id, name, description)| {
        let description = match id {
            "ultrafast" => "Even faster, more expensive",
            _ => description,
        };
        choice(id, name, Some(description), Some(default))
    }));
    Some(select(
        SERVICE_TIER,
        "Service Tier",
        options,
        Some(default.to_owned()),
    ))
}

fn cyber_access(model: &p::Model) -> Option<OptionDescriptor> {
    let mut programs: Vec<&str> = model
        .available_access_programs
        .as_ref()?
        .cyber
        .iter()
        .map(p::CyberAccessProgram::as_str)
        .collect();
    let default = if programs.contains(&"standard") {
        "standard"
    } else {
        let first = *programs.first()?;
        // Standard stays selectable as an opt-out; Codex rejects it visibly when it must.
        programs.insert(0, "standard");
        first
    };
    let options = programs
        .into_iter()
        .map(|program| {
            let label = match program {
                "standard" => "Standard",
                "daybreakBlue" => "Daybreak Blue",
                "daybreakRed" => "Daybreak Red",
                other => other,
            };
            choice(program, label, None, Some(default))
        })
        .collect();
    Some(select(
        CYBER_ACCESS,
        "Cyber Access",
        options,
        Some(default.to_owned()),
    ))
}

fn set_current(descriptor: &mut OptionDescriptor, value: &str) {
    descriptor.current_value = Some(value.to_owned());
    for option in &mut descriptor.options {
        option.is_default = option.id == value;
    }
}

fn configure(descriptor: &mut OptionDescriptor, configured: &Configured) {
    let has = |options: &[Choice], id: &str| options.iter().any(|option| option.id == id);
    if descriptor.id == SERVICE_TIER
        && let Some(tier) = &configured.service_tier
    {
        let found = [
            tier.as_str(),
            if tier == "fast" { "priority" } else { tier },
        ]
        .into_iter()
        .find(|id| has(&descriptor.options, id));
        if let Some(found) = found {
            set_current(descriptor, found);
        }
    }
    if descriptor.id == CYBER_ACCESS {
        match configured.daybreak {
            // Without a config only an explicit choice is sent.
            None => set_current(descriptor, ""),
            Some(true) => {
                let found = ["daybreakBlue", "daybreakRed"]
                    .into_iter()
                    .find(|id| has(&descriptor.options, id));
                if let Some(found) = found {
                    set_current(descriptor, found);
                }
            }
            Some(false) => {}
        }
        if descriptor.current_value.as_deref() == Some("") {
            descriptor.current_value = None;
        }
    }
}

/// Maps `model/list` entries and picks the default model.
pub(crate) fn map(listed: Vec<p::Model>, configured: &Configured) -> Vec<Model> {
    let mut models: Vec<Model> = listed
        .into_iter()
        .map(|model| {
            let mut descriptors: Vec<OptionDescriptor> = [
                reasoning(&model),
                service_tiers(&model),
                cyber_access(&model).filter(|_| !configured.no_cyber_access),
            ]
            .into_iter()
            .flatten()
            .collect();
            for descriptor in &mut descriptors {
                configure(descriptor, configured);
            }
            Model {
                supports_audio_input: model
                    .input_modalities
                    .iter()
                    .any(|modality| modality.as_str() == "audio"),
                slug: model.model,
                name: model.display_name,
                is_custom: false,
                is_default: model.is_default,
                capabilities: Capabilities {
                    option_descriptors: descriptors,
                },
            }
        })
        .collect();
    let preferred = PREFERRED_DEFAULT_MODELS.iter().find_map(|preferred| {
        models
            .iter()
            .position(|model| family(&model.slug) == *preferred)
    });
    if let Some(preferred) = preferred {
        for (index, model) in models.iter_mut().enumerate() {
            model.is_default = index == preferred;
        }
    }
    models
}
