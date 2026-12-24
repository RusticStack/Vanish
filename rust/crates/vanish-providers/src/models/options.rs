//! What a model's options mean for a selection (`shared/model.ts`).

use std::borrow::Cow;

use vanish_contracts::{
    BooleanProviderOptionDescriptor, ModelCapabilities, ProviderOptionDescriptor,
    ProviderOptionSelection, ProviderOptionSelectionValue as Choice,
    SelectProviderOptionDescriptor,
};

pub(crate) fn selected<'a>(
    selections: &'a [ProviderOptionSelection],
    id: &str,
) -> Option<&'a Choice> {
    selections
        .iter()
        .find(|selection| selection.id == id)
        .map(|selection| &selection.value)
}

pub(crate) fn selected_text<'a>(
    selections: &'a [ProviderOptionSelection],
    id: &str,
) -> Option<&'a str> {
    match selected(selections, id)? {
        Choice::Text(text) => Some(text),
        Choice::Flag(_) => None,
    }
}

pub(crate) fn selected_flag(selections: &[ProviderOptionSelection], id: &str) -> Option<bool> {
    match selected(selections, id)? {
        Choice::Flag(flag) => Some(*flag),
        Choice::Text(_) => None,
    }
}

fn preset(descriptor: &SelectProviderOptionDescriptor) -> Option<&str> {
    descriptor
        .current_value
        .as_deref()
        .or_else(|| default_choice(descriptor))
}

fn default_choice(descriptor: &SelectProviderOptionDescriptor) -> Option<&str> {
    descriptor
        .options
        .iter()
        .find(|option| option.is_default == Some(true))
        .map(|option| option.id.as_str())
}

/// The choice a value stands for: itself if the model offers it, else the model's own.
fn resolve<'a>(
    descriptor: &'a SelectProviderOptionDescriptor,
    raw: Option<&'a str>,
) -> Option<&'a str> {
    let Some(raw) = raw.map(str::trim).filter(|raw| !raw.is_empty()) else {
        return preset(descriptor);
    };
    if descriptor.options.is_empty() {
        return Some(raw);
    }
    if !descriptor.options.iter().any(|option| option.id == raw) {
        return preset(descriptor);
    }
    // Such a value is asked for in the prompt, not set.
    let injected = descriptor
        .prompt_injected_values
        .as_ref()
        .is_some_and(|values| values.iter().any(|value| value == raw));
    if injected {
        default_choice(descriptor)
    } else {
        Some(raw)
    }
}

pub(crate) fn descriptors(capabilities: Option<&ModelCapabilities>) -> &[ProviderOptionDescriptor] {
    capabilities
        .and_then(|capabilities| capabilities.option_descriptors.as_deref())
        .unwrap_or_default()
}

pub(crate) fn select<'a>(
    descriptors: &'a [ProviderOptionDescriptor],
    id: &str,
) -> Option<&'a SelectProviderOptionDescriptor> {
    descriptors.iter().find_map(|descriptor| match descriptor {
        ProviderOptionDescriptor::Select(select) if select.id == id => Some(select),
        _ => None,
    })
}

pub(crate) fn toggle<'a>(
    descriptors: &'a [ProviderOptionDescriptor],
    id: &str,
) -> Option<&'a BooleanProviderOptionDescriptor> {
    descriptors.iter().find_map(|descriptor| match descriptor {
        ProviderOptionDescriptor::Boolean(toggle) if toggle.id == id => Some(toggle),
        _ => None,
    })
}

/// Ultracode was an effort level before it became its own switch; that level ran at `xhigh`.
pub(crate) fn with_ultracode_switch<'a>(
    descriptors: &[ProviderOptionDescriptor],
    selections: &'a [ProviderOptionSelection],
) -> Cow<'a, [ProviderOptionSelection]> {
    if selected_text(selections, "effort") != Some("ultracode")
        || toggle(descriptors, "ultracode").is_none()
    {
        return Cow::Borrowed(selections);
    }
    let mut changed = selections.to_vec();
    for selection in &mut changed {
        if selection.id == "effort" && selection.value == Choice::Text("ultracode".to_owned()) {
            selection.value = Choice::Text("xhigh".to_owned());
        }
    }
    if selected(selections, "ultracode").is_none() {
        changed.push(ProviderOptionSelection {
            id: "ultracode".to_owned(),
            value: Choice::Flag(true),
        });
    }
    Cow::Owned(changed)
}

/// The value of a choice option under a selection.
pub(crate) fn choice(
    descriptors: &[ProviderOptionDescriptor],
    selections: &[ProviderOptionSelection],
    id: &str,
) -> Option<String> {
    let descriptor = select(descriptors, id)?;
    let selections = with_ultracode_switch(descriptors, selections);
    let raw = selected_text(&selections, id).or(descriptor.current_value.as_deref());
    resolve(descriptor, raw)
        .or_else(|| default_choice(descriptor))
        .map(str::to_owned)
}

/// The value of a switch under a selection; `None` when nobody set it.
pub(crate) fn flag(
    descriptors: &[ProviderOptionDescriptor],
    selections: &[ProviderOptionSelection],
    id: &str,
) -> Option<bool> {
    let descriptor = toggle(descriptors, id)?;
    selected_flag(&with_ultracode_switch(descriptors, selections), id).or(descriptor.current_value)
}
