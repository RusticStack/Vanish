//! The models that a setting can name.

use nsh_core::prelude::*;
use vanish_client::Client;
use vanish_client::composer::{self, Driver, OptionKind};

use super::area::{self, Area, At};

/// A value of a choice.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ModelValue {
    /// What is saved.
    pub id: String,
    /// What is shown.
    pub label: String,
}

/// Something a model lets one choose, such as its effort.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ModelOption {
    /// What is saved.
    pub id: String,
    /// What is shown.
    pub label: String,
    /// On or off, as `true` and `false`; it has no choices.
    pub toggle: bool,
    /// What can be chosen.
    pub choices: Vec<ModelValue>,
    /// What holds while nothing is chosen.
    pub default_value: Option<String>,
}

/// A model of an account.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ModelChoice {
    /// The account.
    pub instance_id: String,
    /// The program behind it: `claude`, `codex` or `antigravity`.
    pub provider: String,
    /// The account's name.
    pub account: String,
    /// What is saved.
    pub model: String,
    /// What is shown.
    pub name: String,
    /// What can be chosen for it.
    pub options: Vec<ModelOption>,
    /// It can write titles and commit messages.
    pub writes: bool,
    /// Why the account cannot be used now.
    pub problem: Option<String>,
}

thread_local! {
    static MODELS: Area<(), Vec<ModelChoice>> = area::plain(|changes| changes.config, read);
}

fn read(client: &Client, at: &At, _: &()) -> Vec<ModelChoice> {
    let server = client.server(&at.server);
    let Some(config) = server.as_ref().and_then(|server| server.config.as_deref()) else {
        return Vec::new();
    };
    let mut all = Vec::new();
    for account in composer::providers(config, at.project.as_deref(), None) {
        let known = config
            .providers
            .iter()
            .find(|provider| provider.instance_id.as_str() == account.instance);
        let writes = |model: &str| {
            known.is_some_and(|provider| {
                provider.supports_text_generation != Some(false)
                    && !provider.models.iter().any(|known| {
                        known.slug == model && known.supports_text_generation == Some(false)
                    })
            })
        };
        let provider = match account.driver {
            Driver::Claude => "claude",
            Driver::Codex => "codex",
            Driver::Antigravity => "antigravity",
            // It writes no titles.
            Driver::Replay => continue,
        };
        for model in account.models {
            all.push(ModelChoice {
                instance_id: account.instance.clone(),
                provider: provider.to_owned(),
                account: account.label.clone(),
                writes: writes(&model.slug),
                model: model.slug,
                name: model.name,
                options: model.options.into_iter().map(ModelOption::from).collect(),
                problem: account.problem.clone(),
            });
        }
    }
    all
}

impl From<composer::ModelOption> for ModelOption {
    fn from(option: composer::ModelOption) -> Self {
        Self {
            id: option.id,
            label: option.label,
            toggle: option.kind == OptionKind::Boolean,
            choices: option
                .choices
                .into_iter()
                .map(|choice| ModelValue {
                    id: choice.id,
                    label: choice.label,
                })
                .collect(),
            default_value: option.default_value,
        }
    }
}

/// The models of a server's accounts.
#[module]
pub struct ModelChoices;

#[module]
impl ModelChoices {
    /// Every model, account by account.
    pub fn now(server: String) -> Vec<ModelChoice> {
        area::now(&MODELS, &At::server(server))
    }

    /// Hears every later list.
    pub fn on_change(server: String, #[args(models)] listener: Callback<Vec<ModelChoice>>) -> Stop {
        area::on_change(&MODELS, At::server(server), listener)
    }
}
