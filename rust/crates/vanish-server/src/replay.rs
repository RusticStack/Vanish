//! Whose accounts a server works with. A development build runs only the replay agent of
//! [`vanish_core::sessions::replay`], which starts no program and asks nobody.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::json;
use vanish_contracts::{ProviderInstanceId, ProviderInstanceMutation, ServerSettingsPatch};
use vanish_core::Env;
use vanish_core::sessions::acp::AcpAdapter;
use vanish_core::sessions::replay::{self, DRIVER, NAME, ReplayConfig, SCENES};
use vanish_providers::replay::Scene;
use vanish_settings::settings::Settings;

const ENV: &str = "VANISH_REPLAY";
/// Lets a development build use the accounts of whoever runs it.
const REAL_ACCOUNTS: &str = "VANISH_REAL_ACCOUNTS";

/// Names a folder with fakes of the vendors' programs for a development build. Its `home` is the
/// home folder of the server and its accounts, and nothing outside of it is started or read.
const FAKE_PROGRAMS: &str = "VANISH_FAKE_PROGRAMS";

/// Whose accounts this server works with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Accounts {
    /// Nobody's: it runs the replay agent and nothing else.
    Replay,
    /// Those of the fake programs in this folder.
    Fakes(PathBuf),
    /// Those of whoever runs it.
    Real,
}

impl Accounts {
    /// A development build stays away from real accounts unless it is told otherwise, so that no
    /// test and no screenshot reaches them.
    pub(crate) fn choose(variable: impl Fn(&str) -> Option<String>) -> Self {
        Self::decide(cfg!(debug_assertions), variable)
    }

    fn decide(development: bool, variable: impl Fn(&str) -> Option<String>) -> Self {
        let is_set = |name| variable(name).is_some_and(|value| value == "1");
        if is_set(ENV) {
            return Self::Replay;
        }
        if !development {
            return Self::Real;
        }
        match variable(FAKE_PROGRAMS).map(PathBuf::from) {
            Some(folder) if folder.is_absolute() => Self::Fakes(folder),
            None if is_set(REAL_ACCOUNTS) => Self::Real,
            _ => Self::Replay,
        }
    }

    pub(crate) fn fakes(&self) -> Option<&Path> {
        match self {
            Self::Fakes(folder) => Some(folder),
            Self::Replay | Self::Real => None,
        }
    }
}

/// The longest pause of the replay agent, in milliseconds. Without it a scene takes as long as it
/// was recorded.
const PAUSE: &str = "VANISH_REPLAY_PAUSE";

/// An account in the settings, so that it can be turned off like the others. Kept as it is when
/// it is there.
pub(crate) fn offer(settings: &Settings) -> Result<(), String> {
    let text = |error: &dyn std::fmt::Display| error.to_string();
    let current = settings.get().map_err(|error| text(&error))?;
    if current
        .provider_instances
        .keys()
        .any(|id| id.as_str() == DRIVER)
    {
        return Ok(());
    }
    let account: ProviderInstanceMutation = serde_json::from_value(json!({
        "operation": "upsert",
        "instanceId": DRIVER,
        "instance": { "displayName": NAME, "driver": DRIVER, "enabled": true },
    }))
    .map_err(|error| text(&error))?;
    settings
        .update_provider_instance(&account, &ServerSettingsPatch::default())
        .map_err(|error| text(&error))?;
    Ok(())
}

/// What the list of models shows.
pub(crate) fn scenes() -> Vec<Scene> {
    let scene = |scene: &replay::Scene| Scene {
        id: scene.id.to_owned(),
        name: scene.name.to_owned(),
    };
    SCENES.iter().map(scene).collect()
}

/// The agent of [`offer`].
pub(crate) fn agent(env: Env, attachments_dir: PathBuf) -> Option<AcpAdapter> {
    let pause = std::env::var(PAUSE)
        .ok()
        .and_then(|value| value.parse().ok());
    let config = ReplayConfig {
        instance_id: ProviderInstanceId::new(DRIVER).ok()?,
        attachments_dir,
        longest_pause: pause.map(Duration::from_millis),
    };
    Some(replay::adapter(env, config))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_development_build_keeps_away_from_real_accounts() {
        let decide = |development, set: &[(&str, &str)]| {
            Accounts::decide(development, |name| {
                let (_, value) = set.iter().find(|(known, _)| *known == name)?;
                Some((*value).to_owned())
            })
        };
        let folder = if cfg!(windows) { r"C:\fakes" } else { "/fakes" };
        let fakes = (FAKE_PROGRAMS, folder);
        assert_eq!(decide(true, &[]), Accounts::Replay);
        assert_eq!(decide(true, &[(REAL_ACCOUNTS, "1")]), Accounts::Real);
        assert_eq!(
            decide(true, &[(ENV, "1"), (REAL_ACCOUNTS, "1")]),
            Accounts::Replay
        );
        assert_eq!(
            decide(true, &[(ENV, "0"), (REAL_ACCOUNTS, "0")]),
            Accounts::Replay
        );
        assert_eq!(decide(false, &[]), Accounts::Real);
        assert_eq!(decide(false, &[(ENV, "1")]), Accounts::Replay);
        assert_eq!(decide(false, &[(ENV, "0")]), Accounts::Real);

        assert_eq!(decide(true, &[fakes]), Accounts::Fakes(folder.into()));
        assert_eq!(
            decide(true, &[fakes, (REAL_ACCOUNTS, "1")]),
            Accounts::Fakes(folder.into())
        );
        assert_eq!(decide(true, &[fakes, (ENV, "1")]), Accounts::Replay);
        assert_eq!(decide(false, &[fakes]), Accounts::Real);
        // Not a folder, but not a wish for real accounts either.
        for value in ["", "1", "fakes"] {
            let set = [(FAKE_PROGRAMS, value), (REAL_ACCOUNTS, "1")];
            assert_eq!(decide(true, &set), Accounts::Replay, "{value:?}");
        }
    }
}
