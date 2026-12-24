//! Models and their options: the list shipped with Vanish, the user's own entries, and what the
//! programs list themselves. Replaces `ModelManifest.ts` (without the download), `ModelCatalog.ts`
//! and `codexModelCatalog.ts`.

pub mod claude;
pub mod options;

use std::collections::HashSet;
use std::sync::LazyLock;

use indexmap::IndexMap;
use serde::Deserialize;
use vanish_contracts::{
    CustomModelSetting, DateTimeUtc, ModelCapabilities, ServerProviderModel,
    ServerProviderUpdateRequiredModel, lit,
};

use crate::compat::Policy;
use crate::version;

/// How long a new model is marked as new.
const NEW_BADGE_MILLIS: i64 = 7 * 24 * 60 * 60 * 1000;

/// The list shipped with Vanish. Nothing is downloaded: a newer list comes with a newer Vanish.
#[derive(Debug, Deserialize)]
pub(crate) struct Manifest {
    pub compatibility: Vec<Policy>,
    providers: IndexMap<String, Catalog>,
}

#[expect(clippy::expect_used, reason = "a file of this crate; a test reads it")]
pub(crate) static MANIFEST: LazyLock<Manifest> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../model-manifest.json")).expect("model-manifest.json")
});

/// The shipped models of one provider.
#[derive(Debug, Default, Deserialize)]
pub struct Catalog {
    #[serde(default)]
    defaults: Defaults,
    profiles: IndexMap<String, Profile>,
    models: Vec<Entry>,
}

#[derive(Debug, Default, Deserialize)]
struct Defaults {
    chat: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Profile {
    capabilities: Option<ModelCapabilities>,
    #[serde(default)]
    adapter: ProfileAdapter,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProfileAdapter {
    claude_code: Option<claude::Runtime>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Status {
    Current,
    Legacy,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    slug: String,
    name: String,
    short_name: Option<String>,
    sub_provider: Option<String>,
    aliases: Option<Vec<String>>,
    status: Status,
    released_at: Option<String>,
    profile: Option<String>,
    #[serde(default)]
    adapter: EntryAdapter,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct EntryAdapter {
    claude_code: Option<Versions>,
    codex: Option<Versions>,
}

/// The program versions that know a model.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Versions {
    pub min_version: Option<String>,
    pub max_version_exclusive: Option<String>,
}

impl Entry {
    fn badge(&self, now: DateTimeUtc) -> Option<lit::New> {
        let released = DateTimeUtc::parse(self.released_at.as_deref()?)?.epoch_millis();
        let age = now.epoch_millis() - released;
        (self.status == Status::Current && (0..NEW_BADGE_MILLIS).contains(&age)).then_some(lit::New)
    }
}

/// A model with nothing but its name.
pub(crate) fn plain_model(slug: &str, name: &str) -> ServerProviderModel {
    ServerProviderModel {
        slug: slug.to_owned(),
        name: name.to_owned(),
        short_name: None,
        sub_provider: None,
        aliases: None,
        badge: None,
        is_custom: false,
        is_default: None,
        is_legacy: None,
        supports_text_generation: None,
        supports_audio_input: None,
        capabilities: None,
    }
}

impl Catalog {
    fn profile(&self, entry: &Entry) -> Option<&Profile> {
        self.profiles.get(entry.profile.as_deref()?)
    }

    fn server_model(&self, entry: &Entry, now: DateTimeUtc) -> ServerProviderModel {
        ServerProviderModel {
            short_name: entry.short_name.clone(),
            sub_provider: entry.sub_provider.clone(),
            aliases: entry.aliases.clone(),
            badge: entry.badge(now),
            is_default: (self.defaults.chat.as_deref() == Some(entry.slug.as_str()))
                .then_some(true),
            is_legacy: (entry.status == Status::Legacy).then_some(true),
            capabilities: self
                .profile(entry)
                .and_then(|profile| profile.capabilities.clone()),
            ..plain_model(&entry.slug, &entry.name)
        }
    }

    /// Marks the models of the program's own list that this list calls old, and moves the
    /// default to the model this list prefers. `family` names a model without its vendor's prefix.
    pub(crate) fn apply(&self, models: &mut [ServerProviderModel], family: impl Fn(&str) -> &str) {
        for model in models.iter_mut().filter(|model| !model.is_custom) {
            let entry = self
                .models
                .iter()
                .find(|entry| entry.slug == model.slug)
                .or_else(|| {
                    self.models
                        .iter()
                        .find(|entry| entry.slug == family(&model.slug))
                });
            model.is_legacy = entry
                .is_some_and(|entry| entry.status == Status::Legacy)
                .then_some(true);
        }
        let Some(wanted) = self.defaults.chat.as_deref() else {
            return;
        };
        let position = |matches: &dyn Fn(&str) -> bool| {
            models
                .iter()
                .position(|model| !model.is_custom && matches(&model.slug))
        };
        let Some(target) = position(&|slug| slug == wanted)
            .or_else(|| position(&|slug| family(slug) == family(wanted)))
        else {
            return;
        };
        let Some(previous) = models
            .iter()
            .enumerate()
            .position(|(index, model)| index != target && model.is_default == Some(true))
        else {
            return;
        };
        models[previous].is_default = None;
        let moved = models[previous].aliases.take().unwrap_or_default();
        let model = &mut models[target];
        model.is_default = Some(true);
        let mut aliases = model.aliases.take().unwrap_or_default();
        for alias in moved {
            if !aliases.contains(&alias) {
                aliases.push(alias);
            }
        }
        model.aliases = (!aliases.is_empty()).then_some(aliases);
    }
}

/// The shipped models of a driver.
#[must_use]
pub fn catalog(driver: &str) -> Option<&'static Catalog> {
    MANIFEST.providers.get(driver)
}

/// Bedrock lists OpenAI's models with a prefix.
pub(crate) fn codex_family(slug: &str) -> &str {
    match slug.strip_prefix("openai.") {
        Some(family) if family.starts_with("gpt-") => family,
        _ => slug,
    }
}

/// Current models the installed Codex is too old to list.
pub(crate) fn codex_update_required(
    models: &[ServerProviderModel],
    installed: Option<&str>,
    now: DateTimeUtc,
) -> Vec<ServerProviderUpdateRequiredModel> {
    let Some(installed) = installed.filter(|text| version::is_version(text)) else {
        return Vec::new();
    };
    let listed: HashSet<&str> = models
        .iter()
        .map(|model| codex_family(&model.slug))
        .collect();
    catalog("codex")
        .into_iter()
        .flat_map(|catalog| &catalog.models)
        .filter(|entry| {
            entry.status == Status::Current && !listed.contains(codex_family(&entry.slug))
        })
        .filter_map(|entry| {
            let min_version = entry.adapter.codex.as_ref()?.min_version.clone()?;
            version::compare(installed, &min_version).is_lt().then(|| {
                ServerProviderUpdateRequiredModel {
                    slug: entry.slug.clone(),
                    name: entry.name.clone(),
                    badge: entry.badge(now),
                    min_version,
                }
            })
        })
        .collect()
}

/// A model the user added in the settings.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CustomModel {
    pub slug: String,
    pub name: String,
    pub capabilities: Option<ModelCapabilities>,
}

/// The user's entries, each slug once.
pub(crate) fn custom_models(settings: &[CustomModelSetting]) -> Vec<CustomModel> {
    let mut seen = HashSet::new();
    settings
        .iter()
        .filter_map(|setting| {
            let (slug, name, capabilities) = match setting {
                CustomModelSetting::Text(slug) => (slug, None, None),
                CustomModelSetting::CustomModelEntry(entry) => (
                    &entry.slug,
                    entry.name.as_deref(),
                    entry.capabilities.as_ref(),
                ),
            };
            let slug = slug.trim();
            if slug.is_empty() || !seen.insert(slug.to_owned()) {
                return None;
            }
            let name = name.map(str::trim).filter(|name| !name.is_empty());
            Some(CustomModel {
                slug: slug.to_owned(),
                name: name.unwrap_or(slug).to_owned(),
                capabilities: capabilities.map(|capabilities| ModelCapabilities {
                    option_descriptors: Some(
                        capabilities.option_descriptors.clone().unwrap_or_default(),
                    ),
                    option_profile_id: None,
                }),
            })
        })
        .collect()
}

/// Adds the user's entries to a list and lets them rename its models.
pub(crate) fn with_custom_models(
    mut models: Vec<ServerProviderModel>,
    custom: &[CustomModelSetting],
    default_capabilities: Option<&ModelCapabilities>,
) -> Vec<ServerProviderModel> {
    for entry in custom_models(custom) {
        match models.iter_mut().find(|model| model.slug == entry.slug) {
            Some(model) if entry.name != entry.slug => {
                model.name = entry.name;
                model.short_name = None;
            }
            Some(_) => {}
            None => models.push(ServerProviderModel {
                is_custom: true,
                capabilities: entry.capabilities.or_else(|| default_capabilities.cloned()),
                ..plain_model(&entry.slug, &entry.name)
            }),
        }
    }
    models
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shipped_list_is_consistent() {
        for (driver, catalog) in &MANIFEST.providers {
            let mut slugs = HashSet::new();
            for entry in &catalog.models {
                assert!(slugs.insert(&entry.slug), "{driver}: {} twice", entry.slug);
                assert_eq!(entry.profile.is_some(), catalog.profile(entry).is_some());
                for versions in [&entry.adapter.codex, &entry.adapter.claude_code]
                    .into_iter()
                    .flatten()
                {
                    for text in [&versions.min_version, &versions.max_version_exclusive]
                        .into_iter()
                        .flatten()
                    {
                        assert!(version::is_version(text), "{text}");
                    }
                }
                if let Some(released) = &entry.released_at {
                    assert!(DateTimeUtc::parse(released).is_some(), "{released}");
                }
            }
            assert!(slugs.contains(catalog.defaults.chat.as_ref().unwrap()));
        }
        for policy in &MANIFEST.compatibility {
            policy.check();
        }
    }
}
