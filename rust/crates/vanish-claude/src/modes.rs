//! Which permission modes Claude's settings turn off, read without starting `claude`. The
//! settings are merged by the SDK's `resolveSettings`. Replaces `ClaudeModeAvailability.ts`.

use std::path::Path;

use serde_json::{Map, Value, json};

use crate::account::Account;
use crate::host::{Claude, HostError};

/// The settings that turn auto mode off; the broadest one when several do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SettingsSource {
    Managed,
    User,
    Project,
    Other,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ModeAvailability {
    pub bypass_disabled: bool,
    /// A setting cannot say what Claude decides at start-up, so `None` is no promise.
    pub auto_disabled_by: Option<SettingsSource>,
}

fn auto_disabled(settings: &Value) -> bool {
    settings["disableAutoMode"] == "disable"
        || settings["permissions"]["disableAutoMode"] == "disable"
}

fn bypass_disabled(settings: &Value) -> bool {
    settings["permissions"]["disableBypassPermissionsMode"] == "disable"
}

/// The notice for a session that asked for auto mode and did not get it.
#[must_use]
pub fn auto_unavailable_message(reason: Option<SettingsSource>) -> String {
    let why = match reason {
        Some(SettingsSource::Managed) => "your organization's Claude settings turn auto mode off",
        Some(SettingsSource::User) => "your Claude settings turn auto mode off",
        Some(SettingsSource::Project) => "this project's Claude settings turn auto mode off",
        Some(SettingsSource::Other) => "Claude's settings turn auto mode off",
        None => {
            return "Asking about each action: Claude's auto mode is unavailable here, and Claude did not say why. Some models have none. Switch this thread to Supervised or Auto-accept edits, or try another model.".to_owned();
        }
    };
    let or_change = if reason == Some(SettingsSource::Managed) {
        ""
    } else {
        ", or change the setting"
    };
    format!(
        "Asking about each action: {why}. Switch this thread to Supervised or Auto-accept edits{or_change}."
    )
}

/// What the organization's server sent, as the CLI cached it in the account's folder.
async fn remote_settings(account: &Account) -> Value {
    let path = account.resolved_config_dir().join("remote-settings.json");
    let Ok(text) = tokio::fs::read(&path).await else {
        return json!({});
    };
    serde_json::from_slice(&text).unwrap_or_else(|error| {
        tracing::debug!(%error, "ignored unreadable remote settings");
        json!({})
    })
}

fn availability(resolved: &Value, remote: &Value, flag: &Value) -> ModeAvailability {
    let effective = &resolved["effective"];
    let all = [effective, remote, flag];
    let auto_disabled_by = all.iter().any(|s| auto_disabled(s)).then(|| {
        let listed = resolved["sources"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|s| auto_disabled(&s["settings"]))
            .map(|s| match s["source"].as_str() {
                Some("managed") => SettingsSource::Managed,
                Some("user") => SettingsSource::User,
                Some("project" | "local") => SettingsSource::Project,
                _ => SettingsSource::Other,
            });
        // The app's own flag settings are the person's, like user settings.
        let ours = auto_disabled(flag).then_some(SettingsSource::User);
        let theirs = auto_disabled(remote).then_some(SettingsSource::Managed);
        listed
            .chain(ours)
            .chain(theirs)
            .min()
            .unwrap_or(SettingsSource::Other)
    });
    ModeAvailability {
        bypass_disabled: all.iter().any(|s| bypass_disabled(s)),
        auto_disabled_by,
    }
}

impl Claude {
    /// What the settings of `account` and of the project in `cwd` allow. `settings` are the
    /// flag settings a session would get.
    ///
    /// # Errors
    ///
    /// When the worker or the SDK fails.
    pub async fn mode_availability(
        &self,
        account: &Account,
        cwd: Option<&Path>,
        settings: &Map<String, Value>,
    ) -> Result<ModeAvailability, HostError> {
        let remote = remote_settings(account).await;
        let mut options = json!({ "serverManagedSettings": remote });
        if let Some(cwd) = cwd {
            options["cwd"] = json!(cwd);
        }
        // The function reads the account from the environment of its process.
        let resolved = self
            .with_environment(account.environment())
            .call_sdk("resolveSettings", json!([options]))
            .await?;
        Ok(availability(
            &resolved,
            &remote,
            &Value::Object(settings.clone()),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_broadest_source_is_named() {
        let off = json!({ "disableAutoMode": "disable" });
        let resolved = json!({ "effective": off, "sources": [
            { "source": "project", "settings": off },
            { "source": "user", "settings": off },
        ] });
        let none = json!({});
        let found = availability(&resolved, &none, &none);
        assert_eq!(found.auto_disabled_by, Some(SettingsSource::User));
        let found = availability(&resolved, &off, &none);
        assert_eq!(found.auto_disabled_by, Some(SettingsSource::Managed));
        let bypass = json!({ "permissions": { "disableBypassPermissionsMode": "disable" } });
        assert_eq!(
            availability(&json!({ "effective": {} }), &none, &bypass),
            ModeAvailability {
                bypass_disabled: true,
                auto_disabled_by: None
            }
        );
    }
}
