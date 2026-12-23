//! What a model selection means for Claude Code (`claudeModelOptions.ts`) and which changes a
//! running process takes without a restart.

use serde_json::{Map, Value, json};
use vanish_contracts::{ModelSelection, ProviderOptionSelectionValue, ProviderOptionSelections};

/// The effort levels of the `claude` program.
const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// A selection as the program takes it. The app's model catalog makes it, or
/// [`CompiledModel::plain`] without one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CompiledModel {
    pub api_model: String,
    pub effort: Option<String>,
    /// `ultrathink`: asked for in the prompt's own words.
    pub ultrathink: bool,
    pub thinking: Option<bool>,
    pub fast_mode: Option<bool>,
    pub ultracode: Option<bool>,
    /// A custom model named like a family alias, which the program would otherwise expand.
    pub pinned_alias: Option<String>,
    /// Tokens of the context window, when the catalog knows it.
    pub context_window: Option<u64>,
}

fn option<'a>(
    options: Option<&'a ProviderOptionSelections>,
    id: &str,
) -> Option<&'a ProviderOptionSelectionValue> {
    options?
        .0
        .iter()
        .find(|option| option.id == id)
        .map(|option| &option.value)
}

impl CompiledModel {
    /// The selection taken at its word.
    #[must_use]
    pub fn plain(selection: &ModelSelection) -> Self {
        let options = selection.options.as_ref();
        let text = |id: &str| match option(options, id)? {
            ProviderOptionSelectionValue::Text(text) => Some(text.trim()),
            ProviderOptionSelectionValue::Flag(_) => None,
        };
        let flag = |id: &str| match option(options, id)? {
            ProviderOptionSelectionValue::Flag(flag) => Some(*flag),
            ProviderOptionSelectionValue::Text(_) => None,
        };
        let effort = text("effort");
        let mut api_model = selection.model.clone();
        if text("contextWindow") == Some("1m") && !api_model.ends_with("[1m]") {
            api_model.push_str("[1m]");
        }
        Self {
            context_window: api_model.ends_with("[1m]").then_some(1_000_000),
            api_model,
            effort: effort
                .filter(|effort| EFFORTS.contains(effort))
                .map(str::to_owned),
            ultrathink: effort == Some("ultrathink"),
            thinking: flag("thinking"),
            fast_mode: flag("fastMode"),
            ultracode: flag("ultracode"),
            pinned_alias: None,
        }
    }

    /// The flag settings the selection adds.
    pub(super) fn settings(&self) -> Map<String, Value> {
        [
            ("alwaysThinkingEnabled", self.thinking),
            ("fastMode", self.fast_mode),
            ("ultracode", self.ultracode),
        ]
        .into_iter()
        .filter_map(|(key, value)| Some((key.to_owned(), json!(value?))))
        .collect()
    }

    /// Thinking requires a new process, and so does dropping an effort, which reloads the
    /// user's own settings instead of the model's defaults.
    pub(super) fn applies_live(&self, next: &Self) -> bool {
        self.thinking == next.thinking
            && (next.effort.is_some() || self.effort.is_none())
            && self.pinned_alias == next.pinned_alias
    }

    /// What `applyFlagSettings` takes to bring a running process to this selection.
    pub(super) fn flag_settings(&self) -> Value {
        let mut settings = json!({ "fastMode": self.fast_mode, "ultracode": self.ultracode });
        if let Some(effort) = &self.effort {
            settings["effortLevel"] = json!(effort);
        }
        settings
    }

    /// The prompt as it is sent, with the words that ask for `ultrathink`.
    pub(super) fn prompt(&self, text: &str) -> String {
        let text = text.trim();
        if !self.ultrathink
            || text.is_empty()
            || is_slash_command(text)
            || text.starts_with("Ultrathink:")
        {
            return text.to_owned();
        }
        format!("Ultrathink:\n{text}")
    }
}

/// `/name args`, which a prefix would keep the program from running.
pub(super) fn is_slash_command(text: &str) -> bool {
    let Some(rest) = text.strip_prefix('/') else {
        return false;
    };
    let name = rest.split(char::is_whitespace).next().unwrap_or_default();
    !name.is_empty() && !name.contains('/')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prompt_asks_for_ultrathink_unless_it_is_a_command() {
        let model = CompiledModel {
            ultrathink: true,
            ..CompiledModel::default()
        };
        assert_eq!(model.prompt(" think "), "Ultrathink:\nthink");
        assert_eq!(model.prompt("/compact now"), "/compact now");
        assert_eq!(
            model.prompt("/usr/bin is missing"),
            "Ultrathink:\n/usr/bin is missing"
        );
        assert_eq!(model.prompt("Ultrathink: already"), "Ultrathink: already");
    }

    #[test]
    fn the_long_context_window_is_part_of_the_model_name() {
        let selection: ModelSelection = serde_json::from_value(json!({
            "instanceId": "claudeAgent",
            "model": "claude-opus-5-6",
            "options": [{ "id": "contextWindow", "value": "1m" }, { "id": "effort", "value": "high" }],
        }))
        .unwrap();
        let model = CompiledModel::plain(&selection);
        assert_eq!(model.api_model, "claude-opus-5-6[1m]");
        assert_eq!(model.effort.as_deref(), Some("high"));
    }
}
