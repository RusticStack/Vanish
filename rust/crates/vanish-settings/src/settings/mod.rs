//! The settings service (`serverSettings.ts`): a sparse `settings.json`, secrets kept beside
//! it, and the patches clients send.
//!
//! The calls read and write files; call them from a blocking thread in async code.

pub mod patch;
mod shape;

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde_json::Value;
use tokio::sync::broadcast;
use vanish_contracts::{
    ProviderInstanceMutation, ServerSettings, ServerSettingsError, ServerSettingsOperation,
    ServerSettingsPatch,
};
use vanish_http::secrets::SecretStore;
use vanish_http::settings_secrets::{self as secrets, Change};

use crate::{files, watch};

pub type Result<T> = std::result::Result<T, Box<ServerSettingsError>>;

/// The file as read: normalized, with markers where secrets are stored apart.
struct Stored {
    value: Value,
    /// Why the file is not in use.
    failure: Option<String>,
}

pub struct Settings {
    path: PathBuf,
    secrets: SecretStore,
    /// Held over every read-and-write; holds the settings last handed out.
    cache: Mutex<Option<Arc<ServerSettings>>>,
    changes: broadcast::Sender<Arc<ServerSettings>>,
    /// Why the file last read is not in use.
    failure: tokio::sync::watch::Sender<Option<String>>,
}

fn defaults() -> Value {
    let mut defaults = serde_json::to_value(ServerSettings::default()).unwrap_or_default();
    shape::normalize(&mut defaults);
    defaults
}

/// The reason without the value that does not fit: it may be a secret in the wrong place.
fn why_unreadable(error: &serde_json::Error) -> String {
    let text = error.to_string();
    if !error.is_data() || text.starts_with("missing field") {
        return text;
    }
    match text.rsplit_once(", expected ") {
        Some((_, expected)) => format!("a value does not fit its setting, expected {expected}"),
        None => "a value does not fit its setting".to_owned(),
    }
}

impl Settings {
    #[must_use]
    pub fn new(path: PathBuf, secrets: SecretStore) -> Self {
        Self {
            path,
            secrets,
            cache: Mutex::new(None),
            changes: broadcast::Sender::new(16),
            failure: tokio::sync::watch::Sender::new(None),
        }
    }

    fn error(
        &self,
        operation: ServerSettingsOperation,
        cause: impl ToString,
    ) -> Box<ServerSettingsError> {
        Box::new(ServerSettingsError {
            tag: Default::default(),
            settings_path: self.path.display().to_string(),
            operation,
            provider_instance_id: None,
            environment_variable: None,
            managed_setting: None,
            managed_by: None,
            provider_label: None,
            cause: Some(Value::String(cause.to_string())),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Option<Arc<ServerSettings>>> {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The typed, normalized form of a settings value.
    fn check(&self, value: &Value) -> Result<Value> {
        let typed: ServerSettings = serde_json::from_value(value.clone())
            .map_err(|error| self.error(ServerSettingsOperation::Normalize, error))?;
        let mut value = serde_json::to_value(typed)
            .map_err(|error| self.error(ServerSettingsOperation::Normalize, error))?;
        shape::normalize(&mut value);
        Ok(value)
    }

    fn decode(&self, text: &str) -> std::result::Result<Value, String> {
        let mut file = files::parse_lenient(text).map_err(|error| why_unreadable(&error))?;
        shape::read_hand_written(&mut file);
        let typed: ServerSettings =
            serde_json::from_value(file).map_err(|error| why_unreadable(&error))?;
        let mut value = serde_json::to_value(typed).map_err(|error| error.to_string())?;
        shape::normalize(&mut value);
        Ok(value)
    }

    fn write_file(&self, settings: &Value) -> Result<()> {
        let sparse = shape::strip_defaults(settings, &defaults());
        files::pretty_json(&sparse)
            .map_err(io::Error::from)
            .and_then(|bytes| files::write_atomic(&self.path, &bytes))
            .map_err(|error| self.error(ServerSettingsOperation::WriteFile, error))
    }

    fn load(&self) -> Result<Stored> {
        let stored = self.read()?;
        self.failure.send_if_modified(|failure| {
            let changed = *failure != stored.failure;
            failure.clone_from(&stored.failure);
            changed
        });
        Ok(stored)
    }

    /// Reads the file, moving secrets typed into it to the secret store.
    fn read(&self) -> Result<Stored> {
        let text = match std::fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(Stored {
                    value: defaults(),
                    failure: None,
                });
            }
            Err(error) => return Err(self.error(ServerSettingsOperation::ReadFile, error)),
        };
        Ok(match self.decode(&text) {
            Ok(value) => {
                let moved = secrets::move_inline(&value, &self.secrets);
                if moved != value {
                    self.write_file(&moved)?;
                }
                Stored {
                    value: moved,
                    failure: None,
                }
            }
            // The file stays on disk for the user to repair.
            Err(failure) => {
                tracing::warn!(%failure, "failed to parse settings.json, using defaults");
                let mut value = defaults();
                shape::turn_off_opt_ins(&mut value);
                Stored {
                    value,
                    failure: Some(failure),
                }
            }
        })
    }

    /// Settings for the server's own use: secrets filled in, and a text generation model whose
    /// provider is on.
    fn effective(&self, stored: &Value) -> Result<ServerSettings> {
        let mut full = secrets::materialize(stored, &self.secrets)
            .map_err(|error| self.error(ServerSettingsOperation::ReadSecret, error))?;
        shape::resolve_text_generation(&mut full);
        serde_json::from_value(full)
            .map_err(|error| self.error(ServerSettingsOperation::Normalize, error))
    }

    /// The settings in force, secrets included. Send [`for_client`](Self::for_client) to clients.
    ///
    /// # Errors
    /// If the file or a secret cannot be read.
    pub fn get(&self) -> Result<Arc<ServerSettings>> {
        let mut cache = self.lock();
        if let Some(settings) = cache.as_ref() {
            return Ok(Arc::clone(settings));
        }
        let settings = Arc::new(self.effective(&self.load()?.value)?);
        *cache = Some(Arc::clone(&settings));
        Ok(settings)
    }

    /// The settings as a client may see them: no secret, only whether one is stored.
    ///
    /// # Errors
    /// If the settings cannot be written as JSON and read back.
    pub fn for_client(&self, settings: &ServerSettings) -> Result<ServerSettings> {
        let value = serde_json::to_value(settings)
            .map_err(|error| self.error(ServerSettingsOperation::Normalize, error))?;
        let mut redacted = secrets::redact(&value);
        // A provider kind this server does not know may hold credentials in its config.
        if let Some(providers) = redacted["secretProviders"].as_object_mut() {
            for (_, provider) in providers {
                if provider["kind"] != "one_password"
                    && let Some(provider) = provider.as_object_mut()
                {
                    provider.remove("config");
                }
            }
        }
        serde_json::from_value(redacted)
            .map_err(|error| self.error(ServerSettingsOperation::Normalize, error))
    }

    /// Why the settings file is not in use, if it is not. Known once the settings were read.
    #[must_use]
    pub fn file_failure(&self) -> tokio::sync::watch::Receiver<Option<String>> {
        self.failure.subscribe()
    }

    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<Arc<ServerSettings>> {
        self.changes.subscribe()
    }

    /// Reads the file again and tells subscribers if the settings changed.
    ///
    /// # Errors
    /// If the file cannot be read.
    pub fn reload(&self) -> Result<()> {
        let mut cache = self.lock();
        let stored = self.load()?.value;
        let settings = self.effective(&stored).or_else(|error| {
            tracing::warn!(%error, "failed to read settings secrets");
            serde_json::from_value(stored)
                .map_err(|error| self.error(ServerSettingsOperation::Normalize, error))
        })?;
        if cache.as_deref() != Some(&settings) {
            let settings = Arc::new(settings);
            *cache = Some(Arc::clone(&settings));
            // No subscriber is not an error.
            let _ = self.changes.send(settings);
        }
        Ok(())
    }

    /// Reloads whenever the file changes, until the returned task is aborted.
    ///
    /// # Errors
    /// If the folder of the file cannot be created.
    pub fn watch(self: &Arc<Self>) -> Result<tokio::task::JoinHandle<()>> {
        if let Some(folder) = self.path.parent() {
            std::fs::create_dir_all(folder)
                .map_err(|error| self.error(ServerSettingsOperation::PrepareDirectory, error))?;
        }
        let mut watch = watch::file(&self.path);
        let this = Arc::clone(self);
        Ok(tokio::spawn(async move {
            while watch.changed().await.is_some() {
                let this = Arc::clone(&this);
                let reloaded = tokio::task::spawn_blocking(move || this.reload()).await;
                if let Ok(Err(error)) = reloaded {
                    tracing::warn!(%error, "failed to reload settings");
                }
            }
        }))
    }

    /// Applies changes to the stored secrets, all or none as far as the store allows. Returns
    /// what undoes them.
    fn apply_secrets(&self, changes: &[Change]) -> Result<Vec<(String, Option<Vec<u8>>)>> {
        let read = |name: &str| {
            self.secrets
                .get(name)
                .map_err(|error| self.error(ServerSettingsOperation::ReadSecret, error))
        };
        // Every copy reads its source first, so a rename that swaps two names moves both.
        let mut copies = Vec::new();
        for change in changes {
            if let Change::Copy { from, .. } = change {
                copies.push((change.name(), read(from)?));
            }
        }
        let mut undo = Vec::new();
        for change in changes {
            let name = change.name();
            let value = match change {
                Change::Write { value, .. } => Some(value.clone().into_bytes()),
                // With nothing to copy the target goes: it belongs to the replaced config.
                Change::Copy { .. } => copies
                    .iter()
                    .find(|(target, _)| *target == name)
                    .and_then(|(_, source)| source.clone()),
                Change::Remove { .. } => None,
            };
            let applied = read(name).and_then(|previous| {
                // A store can change something and still report a failure.
                undo.push((name.to_owned(), previous));
                match &value {
                    Some(value) => self
                        .secrets
                        .set(name, value)
                        .map_err(|e| self.error(ServerSettingsOperation::WriteSecret, e)),
                    None => self
                        .secrets
                        .remove(name)
                        .map_err(|e| self.error(ServerSettingsOperation::RemoveSecret, e)),
                }
            });
            if let Err(error) = applied {
                self.undo_secrets(undo);
                return Err(error);
            }
        }
        Ok(undo)
    }

    fn undo_secrets(&self, undo: Vec<(String, Option<Vec<u8>>)>) {
        for (name, previous) in undo.into_iter().rev() {
            let restored = match previous {
                Some(value) => self.secrets.set(&name, &value),
                None => self.secrets.remove(&name),
            };
            if let Err(error) = restored {
                tracing::warn!(%error, "failed to roll back a settings secret");
            }
        }
    }

    /// The one write path: reads the file, lets `change` rewrite it, moves secrets out, writes
    /// and publishes. `Ok(None)` from `change` leaves everything as it is.
    fn write(
        &self,
        change: impl FnOnce(&Value) -> Result<Option<Value>>,
    ) -> Result<Arc<ServerSettings>> {
        let mut cache = self.lock();
        let stored = self.load()?;
        if let Some(failure) = stored.failure {
            return Err(self.error(ServerSettingsOperation::ReadFile, failure));
        }
        let current = stored.value;
        let Some(updated) = change(&current)? else {
            let settings = Arc::new(self.effective(&current)?);
            *cache = Some(Arc::clone(&settings));
            return Ok(settings);
        };
        let updated = secrets::with_echoed_references(&current, &updated);
        let updated = secrets::without_redirected(&current, &updated);
        let updated = self.check(&updated)?;
        let updated = secrets::without_removed_provider_references(&current, &updated);
        let (next, changes) = secrets::plan(&current, &updated);
        let next = self.check(&next)?;
        let undo = self.apply_secrets(&changes)?;
        let written = self
            .effective(&next)
            .and_then(|settings| self.write_file(&next).map(|()| settings));
        match written {
            Ok(settings) => {
                let settings = Arc::new(settings);
                *cache = Some(Arc::clone(&settings));
                let _ = self.changes.send(Arc::clone(&settings));
                Ok(settings)
            }
            Err(error) => {
                self.undo_secrets(undo);
                Err(error)
            }
        }
    }

    fn patch_value(&self, patch: &ServerSettingsPatch) -> Result<Value> {
        let patch = serde_json::to_value(patch)
            .map_err(|error| self.error(ServerSettingsOperation::Normalize, error))?;
        for (id, entry) in patch["secretProviders"].as_object().into_iter().flatten() {
            if entry.is_null() {
                continue;
            }
            let kind = entry["kind"].as_str().unwrap_or_default();
            let problem = if kind != "one_password" {
                format!("Unsupported secret provider kind: {kind}.")
            } else if entry["config"]["account"].as_str().is_none() {
                format!("Invalid {kind} config for secret provider {id}.")
            } else {
                continue;
            };
            return Err(self.error(ServerSettingsOperation::WriteSecretProvider, problem));
        }
        Ok(patch)
    }

    /// Applies a client's patch.
    ///
    /// # Errors
    /// If the file is unreadable, the result is invalid, or a write fails; nothing changes then.
    pub fn update(&self, patch: &ServerSettingsPatch) -> Result<Arc<ServerSettings>> {
        let patch = self.patch_value(patch)?;
        self.write(|current| Ok(Some(patch::apply(current, &patch))))
    }

    /// As [`update`](Self::update), unless `guard` refuses the settings as they are now.
    ///
    /// # Errors
    /// As [`update`](Self::update).
    pub fn update_if(
        &self,
        patch: &ServerSettingsPatch,
        guard: impl FnOnce(&ServerSettings) -> bool,
    ) -> Result<Arc<ServerSettings>> {
        let patch = self.patch_value(patch)?;
        self.write(|current| {
            let allowed = guard(&self.effective(current)?);
            Ok(allowed.then(|| patch::apply(current, &patch)))
        })
    }

    /// Creates, replaces or removes one provider instance. Its account folder is the vendor's
    /// program's and is never touched.
    ///
    /// # Errors
    /// As [`update`](Self::update), and if an instance to create already exists.
    pub fn update_provider_instance(
        &self,
        mutation: &ProviderInstanceMutation,
        patch: &ServerSettingsPatch,
    ) -> Result<Arc<ServerSettings>> {
        let patch = self.patch_value(patch)?;
        let mutation = serde_json::to_value(mutation)
            .map_err(|error| self.error(ServerSettingsOperation::Normalize, error))?;
        let id = mutation["instanceId"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        self.write(|current| {
            if mutation["operation"] == "create" && current["providerInstances"].get(&id).is_some()
            {
                let mut error = self.error(ServerSettingsOperation::CreateProviderInstance, "");
                error.cause = None;
                error.provider_instance_id = Some(id.clone());
                return Err(error);
            }
            let mut next = patch::apply(current, &patch);
            mutate_instance(&mut next, &mutation, &id);
            Ok(Some(next))
        })
    }

    /// Sets or removes one MCP server in a project's overrides.
    ///
    /// # Errors
    /// As [`update`](Self::update).
    pub fn update_project_mcp_server(
        &self,
        project: &str,
        name: &str,
        server: Option<Value>,
    ) -> Result<Arc<ServerSettings>> {
        self.write(|current| {
            let mut next = current.clone();
            patch::set_project_mcp_server(&mut next, project, name, server);
            Ok(Some(next))
        })
    }

    /// Rewrites one project's overrides from the latest ones.
    ///
    /// # Errors
    /// As [`update`](Self::update).
    pub fn update_project_overrides(
        &self,
        project: &str,
        change: impl FnOnce(Option<&Value>) -> Value,
    ) -> Result<Arc<ServerSettings>> {
        self.write(|current| {
            let mut next = current.clone();
            let entry = change(current["projectSettingsOverrides"].get(project));
            next["projectSettingsOverrides"][project] = entry;
            Ok(Some(next))
        })
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

const PROJECT_SELECTIONS: [&str; 3] = [
    "defaultModelSelection",
    "textGenerationModelSelection",
    "sourceControlWriterModelSelection",
];
const NULLABLE_SELECTIONS: [&str; 3] = [
    "defaultModelSelection",
    "fallbackModelSelection",
    "sourceControlWriterModelSelection",
];

fn mutate_instance(settings: &mut Value, mutation: &Value, id: &str) {
    if mutation["operation"] != "remove" {
        settings["providerInstances"][id] = mutation["instance"].clone();
        return;
    }
    let removed = settings["providerInstances"]
        .as_object_mut()
        .and_then(|instances| instances.shift_remove(id));
    // Resetting a built-in default keeps its per project switches; a custom id may be reused,
    // and a new instance must inherit nothing that named the removed one.
    if removed.is_none_or(|instance| instance["driver"] == id) {
        return;
    }
    let names = |selection: &Value| selection["instanceId"] == id;
    if let Some(projects) = settings["projectSettingsOverrides"].as_object_mut() {
        for (_, entry) in projects {
            let Some(entry) = entry.as_object_mut() else {
                continue;
            };
            if let Some(instances) = entry
                .get_mut("providerInstances")
                .and_then(Value::as_object_mut)
            {
                instances.shift_remove(id);
            }
            for key in PROJECT_SELECTIONS {
                if entry.get(key).is_some_and(names) {
                    entry.shift_remove(key);
                }
            }
        }
    }
    for key in NULLABLE_SELECTIONS {
        if names(&settings[key]) {
            settings[key] = Value::Null;
        }
    }
    if let Some(favorites) = settings["favorites"].as_array_mut() {
        favorites.retain(|favorite| favorite["provider"] != id);
    }
    if let Some(preferences) = settings["providerModelPreferences"].as_object_mut() {
        preferences.shift_remove(id);
    }
    if names(&settings["textGenerationModelSelection"]) {
        settings["textGenerationModelSelection"] =
            defaults()["textGenerationModelSelection"].clone();
    }
}
