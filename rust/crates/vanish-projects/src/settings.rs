//! The project defaults a client sends with a project. They live in the settings, where the app's
//! editor saves them.

use serde_json::{Map, Value, json};
use vanish_contracts::ProjectId;

use crate::host::ProjectSettings;

/// Changes to one project's overrides: a value to set, or `None` to inherit the machine's again.
#[derive(Default)]
pub(crate) struct Defaults(Vec<(&'static str, Option<Value>)>);

/// What the changed keys held before.
pub(crate) struct Undo(Defaults);

impl Defaults {
    pub(crate) fn set<T: serde::Serialize>(
        &mut self,
        key: &'static str,
        value: Option<&T>,
    ) -> serde_json::Result<()> {
        let value = value.map(serde_json::to_value).transpose()?;
        self.0.push((key, value));
        Ok(())
    }

    fn applied(&self, current: Option<&Value>) -> Map<String, Value> {
        let mut entry = object(current);
        for (key, value) in &self.0 {
            match value {
                Some(value) => {
                    entry.insert((*key).to_owned(), value.clone());
                }
                None => {
                    entry.shift_remove(*key);
                }
            }
        }
        entry
    }

    /// Blocks. `None` when nothing had to change.
    pub(crate) fn save(
        self,
        settings: &dyn ProjectSettings,
        project: &ProjectId,
    ) -> Result<Option<Undo>, String> {
        if self.0.is_empty() {
            return Ok(None);
        }
        let before = object(settings.overrides(project)?.as_ref());
        let after = self.applied(Some(&Value::Object(before.clone())));
        if after == before {
            return Ok(None);
        }
        let keys = self.0.iter().map(|(key, _)| *key);
        let undo = keys.map(|key| (key, before.get(key).cloned())).collect();
        if after.is_empty() {
            settings.remove_overrides(project)?;
        } else {
            settings.change_overrides(
                project,
                Box::new(move |current| Value::Object(self.applied(current))),
            )?;
        }
        Ok(Some(Undo(Self(undo))))
    }
}

impl Undo {
    /// Blocks.
    pub(crate) fn restore(self, settings: &dyn ProjectSettings, project: &ProjectId) {
        if let Err(error) = self.0.save(settings, project) {
            tracing::warn!(%project, %error, "could not take back a refused project's settings");
        }
    }
}

fn object(value: Option<&Value>) -> Map<String, Value> {
    value
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

/// Drops what a deleted project had set, except how its threads' worktrees are cleaned up. Blocks.
pub(crate) fn clear(settings: &dyn ProjectSettings, project: &ProjectId) -> Result<(), String> {
    let Some(entry) = settings.overrides(project)? else {
        return Ok(());
    };
    match entry
        .get("worktreeCleanup")
        .filter(|value| !value.is_null())
    {
        Some(cleanup) => {
            let kept = json!({ "worktreeCleanup": cleanup, "providerInstances": {} });
            settings.change_overrides(project, Box::new(move |_| kept))
        }
        None => settings.remove_overrides(project),
    }
}
