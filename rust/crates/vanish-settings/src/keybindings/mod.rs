//! The keybindings file (`keybindings.ts`): the user's rules over the defaults.

pub mod rules;

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde_json::Value;
use tokio::sync::broadcast;
use vanish_contracts::{
    KeybindingRule, KeybindingsConfigError, ResolvedKeybindingRule, ServerConfigIssue,
    ServerRemoveKeybindingInput, ServerUpsertKeybindingInput,
};

use crate::{files, watch};
use rules::{MAX_KEYBINDINGS, command_name};

#[derive(Debug, Clone, PartialEq)]
pub struct ConfigState {
    pub keybindings: Vec<ResolvedKeybindingRule>,
    pub issues: Vec<ServerConfigIssue>,
}

pub type Result<T> = std::result::Result<T, Box<KeybindingsConfigError>>;

/// One entry of the file. `rule` is none for one this build cannot use; it is kept as written.
struct Entry {
    value: Value,
    rule: std::result::Result<KeybindingRule, String>,
}

enum File {
    Missing,
    Malformed(String),
    Entries(Vec<Entry>),
}

fn entry(value: Value) -> Entry {
    let rule = serde_json::from_value::<KeybindingRule>(value.clone())
        .map_err(|error| error.to_string())
        .and_then(|rule| match rules::compile(&rule) {
            Some(_) => Ok(rule),
            None => Err(format!(
                "Invalid keybinding rule for {}.",
                command_name(&rule.command)
            )),
        });
    Entry { value, rule }
}

#[derive(Debug)]
pub struct Keybindings {
    path: PathBuf,
    /// Held over every read-and-write; holds what was last sent to subscribers.
    last: Mutex<Option<Arc<ConfigState>>>,
    changes: broadcast::Sender<Arc<ConfigState>>,
}

impl Keybindings {
    #[must_use]
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            last: Mutex::new(None),
            changes: broadcast::Sender::new(16),
        }
    }

    fn error(&self, detail: &str, cause: Option<String>) -> Box<KeybindingsConfigError> {
        Box::new(KeybindingsConfigError {
            tag: Default::default(),
            config_path: self.path.display().to_string(),
            detail: detail.to_owned(),
            cause: cause.map(Value::String),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Option<Arc<ConfigState>>> {
        self.last.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn read(&self) -> Result<File> {
        let text = match std::fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(File::Missing),
            Err(error) => {
                return Err(
                    self.error("failed to read keybindings config", Some(error.to_string()))
                );
            }
        };
        Ok(match files::parse_lenient(&text) {
            Ok(Value::Array(values)) => File::Entries(values.into_iter().map(entry).collect()),
            Ok(_) => File::Malformed("expected JSON array".to_owned()),
            Err(error) => File::Malformed(format!("expected JSON array ({error})")),
        })
    }

    fn state_of(file: File) -> ConfigState {
        let mut custom = Vec::new();
        let mut issues = Vec::new();
        match file {
            File::Missing => {}
            File::Malformed(message) => issues.push(ServerConfigIssue::KeybindingsMalformedConfig(
                vanish_contracts::ServerConfigIssueKeybindingsMalformedConfig {
                    kind: Default::default(),
                    message,
                },
            )),
            File::Entries(entries) => {
                for (index, entry) in (0u32..).zip(entries) {
                    match entry.rule {
                        Ok(rule) => custom.push(rule),
                        Err(message) => {
                            tracing::warn!(index, %message, "ignoring invalid keybinding entry");
                            issues.push(ServerConfigIssue::KeybindingsInvalidEntry(
                                vanish_contracts::ServerConfigIssueKeybindingsInvalidEntry {
                                    kind: Default::default(),
                                    message: message.trim().to_owned(),
                                    index: f64::from(index),
                                },
                            ));
                        }
                    }
                }
            }
        }
        ConfigState {
            keybindings: rules::merge_with_defaults(rules::compile_all(&custom)),
            issues,
        }
    }

    fn write(&self, entries: &[Value]) -> Result<()> {
        files::pretty_json(&entries)
            .map_err(io::Error::from)
            .and_then(|bytes| files::write_atomic(&self.path, &bytes))
            .map_err(|error| {
                self.error(
                    "failed to write keybindings config",
                    Some(error.to_string()),
                )
            })
    }

    /// Sends the state to subscribers and remembers it.
    fn publish(&self, last: &mut Option<Arc<ConfigState>>, state: ConfigState) -> Arc<ConfigState> {
        let state = Arc::new(state);
        *last = Some(Arc::clone(&state));
        // No subscriber is not an error.
        let _ = self.changes.send(Arc::clone(&state));
        state
    }

    /// The rules in force and what is wrong with the file.
    ///
    /// # Errors
    /// If the file cannot be read.
    pub fn snapshot(&self) -> Result<Arc<ConfigState>> {
        let mut last = self.lock();
        if let Some(state) = last.as_ref() {
            return Ok(Arc::clone(state));
        }
        let state = Arc::new(Self::state_of(self.read()?));
        *last = Some(Arc::clone(&state));
        Ok(state)
    }

    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<Arc<ConfigState>> {
        self.changes.subscribe()
    }

    /// Reads the file again and tells subscribers if anything changed.
    ///
    /// # Errors
    /// If the file cannot be read.
    pub fn reload(&self) -> Result<Arc<ConfigState>> {
        let mut last = self.lock();
        let state = Self::state_of(self.read()?);
        match last.as_ref() {
            Some(previous) if **previous == state => Ok(Arc::clone(previous)),
            _ => Ok(self.publish(&mut last, state)),
        }
    }

    /// Writes the defaults to a new file, or adds those of commands the file does not name whose
    /// shortcut is still free. A file with problems is left alone.
    ///
    /// # Errors
    /// If the file cannot be read or written.
    pub fn sync_defaults(&self) -> Result<()> {
        let mut last = self.lock();
        *last = None;
        let entries = match self.read()? {
            File::Missing => {
                let defaults: Vec<Value> = rules::DEFAULT_RULES.iter().map(to_value).collect();
                return self.write(&defaults);
            }
            File::Entries(entries) if entries.iter().all(|entry| entry.rule.is_ok()) => entries,
            _ => {
                tracing::warn!("skipping default keybinding sync because the file has issues");
                return Ok(());
            }
        };
        let custom: Vec<&KeybindingRule> = entries
            .iter()
            .filter_map(|entry| entry.rule.as_ref().ok())
            .collect();
        let missing: Vec<&KeybindingRule> = rules::DEFAULT_RULES
            .iter()
            .filter(|default| !custom.iter().any(|rule| rule.command == default.command))
            .filter(|default| {
                let context = rules::shortcut_context(default);
                let taken = custom
                    .iter()
                    .any(|rule| context.is_some() && rules::shortcut_context(rule) == context);
                if taken {
                    tracing::warn!(
                        command = command_name(&default.command),
                        "skipping default keybinding: its shortcut is already used"
                    );
                }
                !taken
            })
            .collect();
        let slots = MAX_KEYBINDINGS.saturating_sub(custom.len());
        if missing.is_empty() || slots == 0 {
            return Ok(());
        }
        // Defaults go first so the user's shortcuts win where conditions overlap.
        let updated: Vec<Value> = missing
            .into_iter()
            .take(slots)
            .map(to_value)
            .chain(entries.iter().map(|entry| entry.value.clone()))
            .collect();
        self.write(&updated)
    }

    fn writable(&self) -> Result<Vec<Entry>> {
        match self.read()? {
            File::Missing => Ok(Vec::new()),
            File::Entries(entries) => Ok(entries),
            File::Malformed(_) => Err(self.error("expected JSON array", None)),
        }
    }

    /// Saves a rule, in place of `input.replace` if given. The oldest entries make room.
    ///
    /// # Errors
    /// If the file is not a list, cannot be written, or has no room.
    pub fn upsert(&self, input: &ServerUpsertKeybindingInput) -> Result<Arc<ConfigState>> {
        let mut last = self.lock();
        let entries = self.writable()?;
        let rule = KeybindingRule {
            key: input.key.clone(),
            command: input.command.clone(),
            when: input.when.clone(),
        };
        let replaced = input.replace.as_ref().map(|replace| {
            rules::identity(&KeybindingRule {
                key: replace.key.clone(),
                command: replace.command.clone(),
                when: replace.when.clone(),
            })
        });
        let same = rules::identity(&rule);
        let goes = |candidate: &KeybindingRule| {
            let identity = rules::identity(candidate);
            identity == same || Some(&identity) == replaced.as_ref()
        };
        let custom: Vec<KeybindingRule> = entries
            .iter()
            .filter_map(|entry| entry.rule.clone().ok())
            .collect();
        // A saved rule overrides every default of its command, so keep the visible siblings.
        let siblings: Vec<Value> = if custom.iter().any(|c| c.command == rule.command)
            || rules::compile(&rule).is_none()
        {
            Vec::new()
        } else {
            let visible = rules::merge_with_defaults(rules::compile_all(&custom));
            rules::DEFAULT_RULES
                .iter()
                .filter(|default| default.command == rule.command && !goes(default))
                .filter(|default| {
                    rules::compile(default).is_some_and(|resolved| visible.contains(&resolved))
                })
                .map(to_value)
                .collect()
        };
        let retained: Vec<Value> = entries
            .into_iter()
            .filter(|entry| entry.rule.as_ref().map_or(true, |rule| !goes(rule)))
            .map(|entry| entry.value)
            .collect();
        let slots = MAX_KEYBINDINGS - 1;
        if !siblings.is_empty() && retained.len() + siblings.len() > slots {
            return Err(self.error(
                "Not enough room to save this shortcut and its inherited shortcuts.",
                None,
            ));
        }
        let excess = retained.len().saturating_sub(slots);
        let next: Vec<Value> = siblings
            .into_iter()
            .chain(retained.into_iter().skip(excess))
            .chain([to_value(&rule)])
            .collect();
        self.write(&next)?;
        let state = Self::state_of(self.read()?);
        Ok(self.publish(&mut last, state))
    }

    /// Removes the entries that are this rule.
    ///
    /// # Errors
    /// If the file is not a list or cannot be written.
    pub fn remove(&self, input: &ServerRemoveKeybindingInput) -> Result<Arc<ConfigState>> {
        let mut last = self.lock();
        let entries = self.writable()?;
        let target = rules::identity(&KeybindingRule {
            key: input.key.clone(),
            command: input.command.clone(),
            when: input.when.clone(),
        });
        let next: Vec<Value> = entries
            .into_iter()
            .filter(|entry| {
                entry
                    .rule
                    .as_ref()
                    .map_or(true, |rule| rules::identity(rule) != target)
            })
            .map(|entry| entry.value)
            .collect();
        self.write(&next)?;
        let state = Self::state_of(self.read()?);
        Ok(self.publish(&mut last, state))
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Reloads whenever the file changes, until the returned task is aborted.
    ///
    /// # Errors
    /// If the folder of the file cannot be created.
    pub fn watch(self: &Arc<Self>) -> Result<tokio::task::JoinHandle<()>> {
        if let Some(folder) = self.path.parent() {
            std::fs::create_dir_all(folder).map_err(|error| {
                self.error(
                    "failed to prepare keybindings config directory",
                    Some(error.to_string()),
                )
            })?;
        }
        let mut watch = watch::file(&self.path);
        let this = Arc::clone(self);
        Ok(tokio::spawn(async move {
            while watch.changed().await.is_some() {
                if let Err(error) = this.reload() {
                    tracing::warn!(%error, "failed to reload keybindings");
                }
            }
        }))
    }
}

fn to_value(rule: &KeybindingRule) -> Value {
    serde_json::to_value(rule).unwrap_or_default()
}
