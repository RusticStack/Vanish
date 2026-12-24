//! The accounts of the settings. Replaces `ProviderInstanceRegistryHydration.ts` and the decoding
//! in `ProviderInstanceRegistry.ts`.

use std::path::{Path, PathBuf};

use indexmap::IndexMap;
use serde::Deserialize;
use serde_json::{Value, json};
use vanish_contracts::{
    AntigravitySettings, ClaudeSettings, CodexSettings, CustomModelSetting, EnvironmentValue,
    ProviderDriverKind, ProviderInstanceConfig, ProviderInstanceId, ServerSettings,
};

/// The kinds of accounts Vanish knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Driver {
    Codex,
    Claude,
    Antigravity,
    /// Replays recorded turns, for work on the interface.
    Replay,
}

impl Driver {
    /// The drivers that have an account without the user adding one.
    #[expect(clippy::expect_used, reason = "the names are constants")]
    #[must_use]
    pub fn id(self) -> ProviderDriverKind {
        ProviderDriverKind::new(self.kind()).expect("valid driver name")
    }

    pub const DEFAULTS: [Self; 3] = [Self::Codex, Self::Claude, Self::Antigravity];

    #[must_use]
    pub fn parse(kind: &str) -> Option<Self> {
        match kind {
            "codex" => Some(Self::Codex),
            "claudeAgent" => Some(Self::Claude),
            "antigravity" => Some(Self::Antigravity),
            "devReplay" => Some(Self::Replay),
            _ => None,
        }
    }

    #[must_use]
    pub fn kind(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claudeAgent",
            Self::Antigravity => "antigravity",
            Self::Replay => "devReplay",
        }
    }

    #[must_use]
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::Claude => "Claude",
            Self::Antigravity => "Antigravity",
            Self::Replay => "Replay (dev)",
        }
    }
}

/// The settings of one account, read for its driver.
#[derive(Debug, Clone, PartialEq)]
pub enum DriverSettings {
    Codex(CodexSettings),
    Claude(ClaudeSettings),
    Antigravity(AntigravitySettings),
    /// The program and its arguments.
    Replay(Vec<String>),
}

impl DriverSettings {
    fn read(driver: Driver, config: Option<&Value>) -> Result<Self, serde_json::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Replay {
            #[serde(default)]
            command_args: Vec<String>,
        }

        let empty = json!({});
        let config = config.unwrap_or(&empty);
        Ok(match driver {
            Driver::Codex => Self::Codex(Deserialize::deserialize(config)?),
            Driver::Claude => Self::Claude(Deserialize::deserialize(config)?),
            Driver::Antigravity => Self::Antigravity(Deserialize::deserialize(config)?),
            Driver::Replay => Self::Replay(Replay::deserialize(config)?.command_args),
        })
    }

    #[must_use]
    pub fn custom_models(&self) -> &[CustomModelSetting] {
        match self {
            Self::Codex(settings) => &settings.custom_models,
            Self::Claude(settings) => &settings.custom_models,
            Self::Antigravity(settings) => &settings.custom_models,
            Self::Replay(_) => &[],
        }
    }

    fn enabled(&self) -> bool {
        match self {
            Self::Codex(settings) => settings.enabled,
            Self::Claude(settings) => settings.enabled,
            Self::Antigravity(settings) => settings.enabled,
            Self::Replay(_) => true,
        }
    }
}

fn config_flag(config: Option<&Value>) -> Option<bool> {
    config?.get("enabled")?.as_bool()
}

/// Whether the account is on. A saved "off" wins wherever it stands.
#[must_use]
pub fn is_enabled(config: &ProviderInstanceConfig) -> bool {
    let inner = config_flag(config.config.as_ref());
    config.enabled != Some(false)
        && inner != Some(false)
        && config
            .enabled
            .or(inner)
            .unwrap_or(config.driver.as_str() != "antigravity")
}

/// The accounts the settings ask for: the user's, one per driver without any, and accounts only
/// a project turned on. With `replay`, also the replay agent.
#[must_use]
pub fn configured(
    settings: &ServerSettings,
    replay: bool,
) -> IndexMap<ProviderInstanceId, ProviderInstanceConfig> {
    let mut instances = settings.provider_instances.clone();
    let replay = replay
        && !instances
            .values()
            .any(|known| known.driver.as_str() == Driver::Replay.kind());
    for driver in Driver::DEFAULTS
        .into_iter()
        .chain(replay.then_some(Driver::Replay))
    {
        if let (Ok(id), Ok(kind)) = (
            ProviderInstanceId::new(driver.kind()),
            ProviderDriverKind::new(driver.kind()),
        ) {
            instances.entry(id).or_insert(ProviderInstanceConfig {
                driver: kind,
                display_name: None,
                accent_color: None,
                environment: None,
                enabled: None,
                usage_access: None,
                config: None,
            });
        }
    }
    // Threads of such a project still go to the account, so it is checked like any other.
    for (id, wanted) in settings
        .project_settings_overrides
        .values()
        .filter_map(|overrides| overrides.provider_instances.as_ref())
        .flatten()
    {
        if wanted.enabled != Some(true) {
            continue;
        }
        if let Some(instance) = instances
            .get_mut(id)
            .filter(|instance| !is_enabled(instance))
        {
            instance.enabled = Some(true);
            if config_flag(instance.config.as_ref()) == Some(false)
                && let Some(config) = &mut instance.config
            {
                config["enabled"] = json!(true);
            }
        }
    }
    instances
}

/// An account as the rest of the crate uses it.
#[derive(Debug, Clone, PartialEq)]
pub struct Instance {
    pub id: ProviderInstanceId,
    pub driver: Driver,
    pub config: ProviderInstanceConfig,
    pub settings: DriverSettings,
    pub enabled: bool,
}

/// Why an account of the settings cannot be used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Unusable {
    #[error("Driver '{0}' is not registered in this build.")]
    UnknownDriver(String),
    #[error("Invalid config for instance '{id}': {detail}")]
    Invalid { id: String, detail: String },
    #[error(
        "Could not read {0} from its secret provider. Enter the value itself in this provider's settings."
    )]
    SecretReference(String),
}

impl Instance {
    /// Reads one account of the settings.
    ///
    /// # Errors
    /// Returns why the account is shown as unavailable.
    pub fn read(
        id: &ProviderInstanceId,
        config: &ProviderInstanceConfig,
    ) -> Result<Self, Unusable> {
        let driver = Driver::parse(config.driver.as_str())
            .ok_or_else(|| Unusable::UnknownDriver(config.driver.to_string()))?;
        let settings = DriverSettings::read(driver, config.config.as_ref()).map_err(|error| {
            Unusable::Invalid {
                id: id.to_string(),
                detail: error.to_string(),
            }
        })?;
        let inner = config_flag(config.config.as_ref());
        let enabled = config.enabled != Some(false)
            && inner != Some(false)
            && config.enabled.unwrap_or_else(|| settings.enabled());
        // A blank credential would fail later with a worse error, or let an inherited one in.
        if enabled {
            let missing: Vec<&str> = config
                .environment
                .iter()
                .flatten()
                .filter(|variable| matches!(variable.value, EnvironmentValue::Secret(_)))
                .map(|variable| variable.name.as_str())
                .collect();
            if !missing.is_empty() {
                return Err(Unusable::SecretReference(missing.join(", ")));
            }
        }
        Ok(Self {
            id: id.clone(),
            driver,
            config: config.clone(),
            settings,
            enabled,
        })
    }

    /// The folder of the user's own `agy` and the name of its data folder, for an account that uses
    /// it in place.
    #[must_use]
    pub fn shared_antigravity(&self, home: &Path) -> Option<(PathBuf, String)> {
        let text = |name: &str| {
            let text = self.config.config.as_ref()?.get(name)?.as_str()?.trim();
            (!text.is_empty()).then(|| text.to_owned())
        };
        let folder = crate::env::expand_home(&text("geminiDir")?, home);
        let data = text("appDataDir").unwrap_or_else(|| vanish_acp::Home::USER_DATA_DIR.to_owned());
        Some((folder, data))
    }

    /// Whether the change from `self` to `next` leaves running sessions valid: only names,
    /// colors, model lists and what may be shown about usage differ.
    #[must_use]
    pub fn keeps_sessions(&self, next: &Self) -> bool {
        fn runtime(config: &ProviderInstanceConfig) -> ProviderInstanceConfig {
            let mut config = config.clone();
            config.display_name = None;
            config.accent_color = None;
            config.usage_access = None;
            let mut inner = config.config.take().unwrap_or_else(|| json!({}));
            if let Some(inner) = inner.as_object_mut() {
                inner.shift_remove("customModels");
            }
            config.config = Some(inner);
            config
        }
        runtime(&self.config) == runtime(&next.config)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn instance(value: Value) -> ProviderInstanceConfig {
        serde_json::from_value(value).unwrap()
    }

    fn read(value: Value) -> Result<Instance, Unusable> {
        Instance::read(&ProviderInstanceId::new("work").unwrap(), &instance(value))
    }

    #[test]
    fn a_saved_off_wins() {
        for (value, expected) in [
            (json!({ "driver": "codex" }), true),
            (json!({ "driver": "antigravity" }), false),
            (json!({ "driver": "antigravity", "enabled": true }), true),
            (
                json!({ "driver": "codex", "enabled": true, "config": { "enabled": false } }),
                false,
            ),
            (
                json!({ "driver": "codex", "enabled": false, "config": { "enabled": true } }),
                false,
            ),
        ] {
            assert_eq!(read(value.clone()).unwrap().enabled, expected, "{value}");
            assert_eq!(is_enabled(&instance(value)), expected);
        }
    }

    #[test]
    fn names_and_model_lists_keep_sessions() {
        let before = read(json!({ "driver": "codex" })).unwrap();
        let named = read(json!({
            "driver": "codex", "displayName": "Work", "config": { "customModels": ["x"] }
        }));
        assert!(before.keeps_sessions(&named.unwrap()));
        let moved = read(json!({ "driver": "codex", "config": { "homePath": "/other" } }));
        assert!(!before.keeps_sessions(&moved.unwrap()));
    }

    #[test]
    fn accounts_that_cannot_be_used_say_why() {
        assert_eq!(
            read(json!({ "driver": "cursor" })).unwrap_err().to_string(),
            "Driver 'cursor' is not registered in this build."
        );
        assert!(matches!(
            read(json!({ "driver": "codex", "config": { "homePath": 5 } })),
            Err(Unusable::Invalid { .. })
        ));
    }
}
