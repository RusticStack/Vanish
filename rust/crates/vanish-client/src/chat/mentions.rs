//! What the words of a chat's messages may name: installed skills and the models of its server.

use std::collections::HashSet;

use vanish_contracts::ServerProvider;

use crate::ServerConfig;
use crate::composer::{provider_label, workspace};

/// `$review` in a text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedSkill {
    pub name: String,
    pub label: String,
    pub description: Option<String>,
    /// Its instructions, when they are a file.
    pub path: Option<String>,
}

/// `model:codex/gpt-6` in a text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedModel {
    pub instance: String,
    pub slug: String,
    pub label: String,
    /// The account, or who made the model.
    pub from: String,
    pub driver: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Mentions {
    pub skills: Vec<NamedSkill>,
    pub models: Vec<NamedModel>,
}

/// A provider names a skill it keeps in memory with an address (`acp://`).
fn is_file(path: &str) -> bool {
    let scheme = path.split_once("://").map(|(scheme, _)| scheme);
    !path.is_empty() && scheme.is_none_or(|scheme| scheme.contains(['/', '\\']))
}

fn skills(provider: &ServerProvider, folder: Option<&str>) -> Vec<NamedSkill> {
    let here = folder.and_then(|folder| workspace(provider, folder));
    let found = here.map_or(&provider.skills, |here| &here.skills);
    let words = |text: Option<&String>| {
        let text = text.map_or("", |text| text.trim());
        (!text.is_empty()).then(|| text.to_owned())
    };
    let mut names = HashSet::new();
    found
        .iter()
        .filter(|skill| names.insert(&skill.name))
        .map(|skill| NamedSkill {
            name: skill.name.clone(),
            label: words(skill.display_name.as_ref()).unwrap_or_else(|| skill.name.clone()),
            description: words(skill.description.as_ref())
                .or_else(|| words(skill.short_description.as_ref())),
            path: is_file(&skill.path).then(|| skill.path.clone()),
        })
        .collect()
}

impl Mentions {
    /// The skills are those of the chat's account in the folder it works in.
    #[must_use]
    pub fn read(config: &ServerConfig, instance: &str, folder: Option<&str>) -> Self {
        let mut providers = config.providers.iter();
        let own = providers.find(|provider| provider.instance_id.as_str() == instance);
        let models = config.providers.iter().flat_map(|provider| {
            let models = provider.models.iter();
            models.map(|model| NamedModel {
                instance: provider.instance_id.as_str().to_owned(),
                slug: model.slug.clone(),
                label: crate::sidebar::model_name(model, provider.driver.as_str()),
                from: model
                    .sub_provider
                    .clone()
                    .unwrap_or_else(|| provider_label(provider)),
                driver: provider.driver.as_str().to_owned(),
            })
        });
        Self {
            skills: own.map_or_else(Vec::new, |provider| skills(provider, folder)),
            models: models.collect(),
        }
    }

    #[must_use]
    pub fn skill(&self, name: &str) -> Option<&NamedSkill> {
        self.skills.iter().find(|skill| skill.name == name)
    }

    #[must_use]
    pub fn model(&self, instance: &str, slug: &str) -> Option<&NamedModel> {
        let is = |model: &&NamedModel| model.instance == instance && model.slug == slug;
        self.models.iter().find(is)
    }
}
