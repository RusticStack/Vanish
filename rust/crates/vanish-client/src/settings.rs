//! The settings screens' side of the servers' settings: what a setting is here and where its value
//! comes from, and the changes the user made until the server has them.
//!
//! A setting is named by its path: `keepAwakeWhileAgentsWork`, or `storageCleanup.logsAfterDays`
//! for one field of a setting that holds several. Plain state without a connection: the binding
//! feeds it snapshots ([`Settings::set_server`]), sends what [`Settings::next_save`] gives and
//! reports the outcome.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};
use vanish_contracts::{ClientServerSettingsPatch, ServerSettings};

use crate::{CommandError, ServerKey};

pub mod archive;
pub mod diagnostics;
pub mod keys;
pub mod mcp;
pub mod project_file;
pub mod projects;
pub mod scripts;
pub mod secrets;
pub mod storage;
pub mod tasks;

#[cfg(test)]
mod tests;

/// The settings a project may set for itself.
const PROJECT_KEYS: &[&str] = &[
    "worktreeCleanup",
    "defaultModelSelection",
    "defaultRuntimeMode",
    "defaultThreadEnvMode",
    "newWorktreesStartFromOrigin",
    "worktreeSubmodules",
    "defaultAutoPull",
    "defaultProjectScripts",
    "enableAgentBrowserAccess",
    "enableAgentDeviceAccess",
    "textGenerationModelSelection",
    "threadTitleInstructions",
    "sourceControlWriterModelSelection",
    "sourceControlWritingStyle",
    "branchNamingMode",
    "branchNamePrefix",
    "branchNameInstructions",
    "sidebarAutoSettleOnMerge",
    "sidebarAutoSettleAfterDays",
    "sidebarAutoSettleKeepPullRequests",
    "continueThreadsAfterServerUpdate",
    "responseStreamingMode",
    "mcpServers",
    "disabledSkills",
];

/// What the repository's project file may say, and what holds when it says nothing.
const PROJECT_FILE_KEYS: &[(&str, &str)] = &[
    ("defaultThreadEnvMode", "local"),
    ("worktreeSubmodules", "recursive"),
];

/// Settings whose entries are added and removed by name instead of replaced as a whole.
const BY_NAME: &[&str] = &["mcpServers", "disabledSkills", "secretProviders"];

/// Lists of names whose members are switched one by one, so that two windows do not undo each
/// other: the list, the patch that switches one member, and its field for on and off.
const SWITCHES: &[(&str, &str, &str)] = &[
    ("eagerMcpServers", "setMcpServerEager", "eager"),
    ("disabledAgentMcpServers", "setAgentMcpServerOff", "off"),
];

/// Whose settings a page shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    AllServers,
    Server(ServerKey),
    Project { server: ServerKey, project: String },
}

/// Where a value comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    BuiltIn,
    Server,
    ProjectFile,
    Project,
}

/// How far a change of the user's is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveState {
    Saved,
    Saving,
    /// The server is away; the change is sent when it is back.
    Waiting,
    /// The server refused it. The value stays until the user tries again or drops it.
    Failed(String),
}

/// One setting as a row shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingState {
    pub path: String,
    pub value: Value,
    pub source: Source,
    /// The servers in scope do not agree; `value` is the first one's.
    pub mixed: bool,
    /// In a project's scope: this setting belongs to the whole server.
    pub server_only: bool,
    pub save: SaveState,
    /// The projects that set this for themselves, outside a project's scope.
    pub overridden_in: Vec<(ServerKey, String)>,
}

/// A patch to send as `server.updateSettings`.
#[derive(Debug)]
pub struct Save {
    pub id: u64,
    pub patch: ClientServerSettingsPatch,
}

#[derive(Debug, Clone, PartialEq)]
enum Progress {
    Queued,
    Sending,
    /// The server took it; it shows until the server's settings say so too.
    Taken,
    Failed(String),
}

#[derive(Debug, Clone)]
struct Edit {
    id: u64,
    project: Option<String>,
    path: String,
    /// `None` puts the setting back: to the built-in value, or to what the project inherits.
    value: Option<Value>,
    progress: Progress,
}

#[derive(Debug, Default)]
struct Server {
    connected: bool,
    /// As the server last said.
    settings: Value,
    /// `settings` with the edits applied.
    shown: Value,
    edits: Vec<Edit>,
    /// What each project's own file says.
    project_files: BTreeMap<String, Value>,
}

/// All servers' settings and the user's unsaved changes.
#[derive(Debug)]
pub struct Settings {
    built_in: Value,
    servers: BTreeMap<ServerKey, Server>,
    last_id: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            built_in: serde_json::to_value(ServerSettings::default()).unwrap_or_default(),
            servers: BTreeMap::new(),
            last_id: 0,
        }
    }
}

impl Settings {
    /// Takes what a server says now: its `ServerSettings`, as whichever struct carried them.
    /// `settings` is `None` while they are not known.
    pub fn set_server(
        &mut self,
        key: ServerKey,
        connected: bool,
        settings: Option<&impl serde::Serialize>,
    ) {
        let Some(settings) = settings.and_then(|settings| serde_json::to_value(settings).ok())
        else {
            if let Some(server) = self.servers.get_mut(&key) {
                server.connected = connected;
            }
            return;
        };
        let server = self.servers.entry(key).or_default();
        server.connected = connected;
        if server.settings != settings {
            server.settings = settings;
            server.edits.retain(|edit| edit.progress != Progress::Taken);
        }
        server.show(&self.built_in);
    }

    pub fn remove_server(&mut self, key: &ServerKey) {
        self.servers.remove(key);
    }

    /// Takes what a project's own file says; `None` when it has none.
    pub fn set_project_file(&mut self, key: &ServerKey, project: &str, file: Option<Value>) {
        if let Some(server) = self.servers.get_mut(key) {
            match file {
                Some(file) => server.project_files.insert(project.to_owned(), file),
                None => server.project_files.remove(project),
            };
        }
    }

    /// The setting at `path` for `scope`; `None` while no server in scope has said its settings.
    #[must_use]
    pub fn state(&self, scope: &Scope, path: &str) -> Option<SettingState> {
        let targets = self.targets(scope);
        let (_, first) = targets.first()?;
        let project = scope.project();
        let server_only = project.is_some() && !is_project_path(path);
        let project = if server_only { None } else { project };
        let (value, source) = first.read(&self.built_in, project, path);
        let mixed = targets[1..]
            .iter()
            .any(|(_, other)| other.read(&self.built_in, project, path).0 != value);
        let save = targets
            .iter()
            .map(|(_, server)| server.save_state(project, path))
            .max_by_key(|state| match state {
                SaveState::Saved => 0,
                SaveState::Saving => 1,
                SaveState::Waiting => 2,
                SaveState::Failed(_) => 3,
            })
            .unwrap_or(SaveState::Saved);
        let overridden_in = if scope.project().is_some() {
            Vec::new()
        } else {
            let own = |(key, server): &(&ServerKey, &Server)| {
                let projects = server.overriding(path).into_iter();
                let key = (*key).clone();
                projects
                    .map(move |project| (key.clone(), project))
                    .collect::<Vec<_>>()
            };
            targets.iter().flat_map(own).collect()
        };
        Some(SettingState {
            path: path.to_owned(),
            value,
            source,
            mixed,
            server_only,
            save,
            overridden_in,
        })
    }

    /// Every place that says something about the setting, the one that decides last.
    #[must_use]
    pub fn layers(&self, scope: &Scope, path: &str) -> Vec<(Source, Value)> {
        let targets = self.targets(scope);
        let Some((_, server)) = targets.first() else {
            return Vec::new();
        };
        let built_in = read(&self.built_in, path);
        let on_server = read(&server.shown, path);
        let otherwise = without_a_choice(path).unwrap_or_else(|| built_in.clone());
        let mut layers = vec![(Source::BuiltIn, otherwise)];
        if let Some(project) = scope.project() {
            if let Some(value) = server.project_file_value(project, path) {
                layers.push((Source::ProjectFile, value));
            }
            if on_server != built_in {
                layers.push((Source::Server, on_server));
            }
            let (value, source) = server.read(&self.built_in, Some(project), path);
            if source == Source::Project {
                layers.push((source, value));
            }
        } else if on_server != built_in {
            layers.push((Source::Server, on_server));
        }
        layers
    }

    /// Changes a setting. It shows at once and is saved as soon as the server can take it.
    pub fn set(&mut self, scope: &Scope, path: &str, value: Value) {
        self.edit(scope, path, Some(value));
    }

    /// Puts a setting back: to the built-in value, or in a project to what it inherits.
    pub fn reset(&mut self, scope: &Scope, path: &str) {
        self.edit(scope, path, None);
    }

    fn edit(&mut self, scope: &Scope, path: &str, value: Option<Value>) {
        let project = scope.project().map(str::to_owned);
        if project.is_some() && !is_project_path(path) {
            return;
        }
        let keys = self.writable(scope);
        for key in keys {
            self.last_id += 1;
            let edit = Edit {
                id: self.last_id,
                project: project.clone(),
                path: path.to_owned(),
                value: value.clone(),
                progress: Progress::Queued,
            };
            if let Some(server) = self.servers.get_mut(&key) {
                // One on its way stays: what it does to the server is not known yet.
                server.edits.retain(|old| {
                    !old.is_for(edit.project.as_deref(), path) || old.progress == Progress::Sending
                });
                server.edits.push(edit);
                server.show(&self.built_in);
            }
        }
    }

    /// Sends a refused change again.
    pub fn retry(&mut self, scope: &Scope, path: &str) {
        self.each_edit(scope, path, |edits, matches| {
            for edit in edits.iter_mut().filter(|edit| matches(edit)) {
                if matches!(edit.progress, Progress::Failed(_)) {
                    edit.progress = Progress::Queued;
                }
            }
        });
    }

    /// Drops an unsaved change, so that the row shows what the server has.
    pub fn discard(&mut self, scope: &Scope, path: &str) {
        self.each_edit(scope, path, |edits, matches| {
            edits.retain(|edit| !matches(edit) || edit.progress == Progress::Sending);
        });
    }

    fn each_edit(
        &mut self,
        scope: &Scope,
        path: &str,
        change: impl Fn(&mut Vec<Edit>, &dyn Fn(&Edit) -> bool),
    ) {
        let project = scope.project();
        for key in self.in_scope(scope) {
            if let Some(server) = self.servers.get_mut(&key) {
                change(&mut server.edits, &|edit| edit.is_for(project, path));
                server.show(&self.built_in);
            }
        }
    }

    /// The next change to send to `key`, planned over what the server has now. One at a time per
    /// server: report its outcome with [`Self::saved`] before the next one is given.
    pub fn next_save(&mut self, key: &ServerKey) -> Option<Save> {
        let built_in = &self.built_in;
        let server = self.servers.get_mut(key)?;
        if !server.connected || server.edits.iter().any(|e| e.progress == Progress::Sending) {
            return None;
        }
        // The base holds what was taken but not said yet; refused changes stay out of it.
        let mut base = server.settings.clone();
        for edit in &server.edits {
            if edit.progress == Progress::Taken {
                edit.apply(&mut base, built_in);
            }
        }
        while let Some(edit) = server
            .edits
            .iter_mut()
            .find(|e| e.progress == Progress::Queued)
        {
            match serde_json::from_value(edit.patch(&base, built_in)) {
                Ok(patch) => {
                    edit.progress = Progress::Sending;
                    return Some(Save { id: edit.id, patch });
                }
                Err(error) => edit.progress = Progress::Failed(error.to_string()),
            }
        }
        None
    }

    /// Takes the outcome of a save.
    pub fn saved(&mut self, key: &ServerKey, id: u64, outcome: Result<(), CommandError>) {
        let built_in = &self.built_in;
        let Some(server) = self.servers.get_mut(key) else {
            return;
        };
        let Some(at) = server.edits.iter().position(|edit| edit.id == id) else {
            return;
        };
        let edit = &mut server.edits[at];
        // A newer change of the same setting replaces this one, whatever became of it.
        let (project, path) = (edit.project.clone(), edit.path.clone());
        edit.progress = match outcome {
            Ok(()) => Progress::Taken,
            Err(CommandError::NotConnected(_) | CommandError::ConnectionLost) => Progress::Queued,
            Err(error) => Progress::Failed(error.to_string()),
        };
        let mut after = server.settings.clone();
        server.edits[at].apply(&mut after, built_in);
        let there = after == server.settings;
        let replaced = server.edits[at + 1..]
            .iter()
            .any(|later| later.is_for(project.as_deref(), &path));
        let progress = &server.edits[at].progress;
        if (there && *progress == Progress::Taken) || (replaced && *progress != Progress::Taken) {
            server.edits.remove(at);
        }
        server.show(built_in);
    }

    fn in_scope(&self, scope: &Scope) -> Vec<ServerKey> {
        match scope {
            Scope::AllServers => self.servers.keys().cloned().collect(),
            Scope::Server(server) | Scope::Project { server, .. } => vec![server.clone()],
        }
    }

    /// The servers a change goes to: the connected ones, or all of them while none is.
    fn writable(&self, scope: &Scope) -> Vec<ServerKey> {
        let keys = self.in_scope(scope);
        let connected: Vec<_> = keys
            .iter()
            .filter(|key| self.servers.get(key).is_some_and(|server| server.connected))
            .cloned()
            .collect();
        if connected.is_empty() {
            keys
        } else {
            connected
        }
    }

    fn targets(&self, scope: &Scope) -> Vec<(&ServerKey, &Server)> {
        self.writable(scope)
            .iter()
            .filter_map(|key| self.servers.get_key_value(key))
            .collect()
    }
}

impl Scope {
    fn project(&self) -> Option<&str> {
        match self {
            Self::Project { project, .. } => Some(project),
            Self::AllServers | Self::Server(_) => None,
        }
    }
}

impl Server {
    fn show(&mut self, built_in: &Value) {
        self.shown = self.settings.clone();
        for edit in &self.edits {
            edit.apply(&mut self.shown, built_in);
        }
    }

    fn save_state(&self, project: Option<&str>, path: &str) -> SaveState {
        match self.edits.iter().rfind(|edit| edit.is_for(project, path)) {
            None => SaveState::Saved,
            Some(edit) => match &edit.progress {
                Progress::Taken => SaveState::Saved,
                Progress::Failed(error) => SaveState::Failed(error.clone()),
                Progress::Queued if !self.connected => SaveState::Waiting,
                Progress::Queued | Progress::Sending => SaveState::Saving,
            },
        }
    }

    fn project_file_value(&self, project: &str, path: &str) -> Option<Value> {
        without_a_choice(path)?;
        self.project_files.get(project)?.get(path).cloned()
    }

    fn read(&self, built_in: &Value, project: Option<&str>, path: &str) -> (Value, Source) {
        let on_server = read(&self.shown, path);
        if let Some(project) = project {
            let own = &self.shown["projectSettingsOverrides"][project];
            let (value, is_own) = read_own(own, &self.shown, path);
            if is_own {
                return (value, Source::Project);
            }
        }
        if on_server.is_null()
            && let Some(otherwise) = without_a_choice(path)
        {
            let of_file = project.and_then(|project| self.project_file_value(project, path));
            return of_file.map_or((otherwise, Source::BuiltIn), |value| {
                (value, Source::ProjectFile)
            });
        }
        let source = if on_server == read(built_in, path) {
            Source::BuiltIn
        } else {
            Source::Server
        };
        (on_server, source)
    }

    fn overriding(&self, path: &str) -> Vec<String> {
        if !is_project_path(path) {
            return Vec::new();
        }
        let projects = self.shown["projectSettingsOverrides"].as_object();
        projects
            .into_iter()
            .flatten()
            .filter(|(_, own)| read_own(own, &self.shown, path).1)
            .map(|(project, _)| project.clone())
            .collect()
    }
}

impl Edit {
    fn is_for(&self, project: Option<&str>, path: &str) -> bool {
        self.project.as_deref() == project && self.path == path
    }

    fn apply(&self, settings: &mut Value, built_in: &Value) {
        if let Some(project) = &self.project {
            let own = self.own_after(settings, project);
            let all = members(&mut settings["projectSettingsOverrides"]);
            if own.is_empty() {
                all.shift_remove(project);
            } else {
                all.insert(project.clone(), own.into());
            }
            return;
        }
        let value = match &self.value {
            Some(value) => value.clone(),
            None => read(built_in, &self.path),
        };
        write(settings, &self.path, value.clone());
        // A cleanup that was set apart from the storage rules has its own copy of them.
        if let Some(rule) = worktree_rule(&self.path)
            && !settings["worktreeCleanup"].is_null()
        {
            let mut rules = cleanup_rules(&settings["worktreeCleanup"], settings);
            rules.insert(rule.to_owned(), value);
            settings["worktreeCleanup"] = json!({"mode": "custom", "rules": rules});
        }
    }

    /// The project's own settings after this change.
    fn own_after(&self, settings: &Value, project: &str) -> Map<String, Value> {
        let before = &settings["projectSettingsOverrides"][project];
        let mut own = before.as_object().cloned().unwrap_or_default();
        if let Some(rule) = worktree_rule(&self.path) {
            let inherited = cleanup_rules(&settings["worktreeCleanup"], settings);
            let mut rules = match own.get("worktreeCleanup") {
                None | Some(Value::Null) => inherited.clone(),
                Some(cleanup) => cleanup_rules(cleanup, settings),
            };
            let back = inherited.get(rule).cloned().unwrap_or_default();
            rules.insert(rule.to_owned(), self.value.clone().unwrap_or(back));
            if self.value.is_none() && rules == inherited {
                own.shift_remove("worktreeCleanup");
            } else {
                let cleanup = json!({"mode": "custom", "rules": rules});
                own.insert("worktreeCleanup".into(), cleanup);
            }
            return own;
        }
        let (key, field) = split(&self.path);
        let Some(field) = field else {
            match &self.value {
                Some(value) => own.insert(key.to_owned(), value.clone()),
                None => own.shift_remove(key),
            };
            return own;
        };
        if BY_NAME.contains(&key) {
            let mut entries = own.get(key).and_then(Value::as_object).cloned();
            let entries = entries.get_or_insert_default();
            match &self.value {
                Some(value) => entries.insert(field.to_owned(), value.clone()),
                None => entries.shift_remove(field),
            };
            if entries.is_empty() {
                own.shift_remove(key);
            } else {
                own.insert(key.to_owned(), entries.clone().into());
            }
            return own;
        }
        // The project keeps the whole setting, so the other fields are written down with it.
        let mut whole = own.get(key).unwrap_or(&settings[key]).clone();
        let value = self.value.clone();
        whole[field] = value.unwrap_or_else(|| settings[key][field].clone());
        if self.value.is_none() && whole == settings[key] {
            own.shift_remove(key);
        } else {
            own.insert(key.to_owned(), whole);
        }
        own
    }

    fn patch(&self, base: &Value, built_in: &Value) -> Value {
        if let Some(project) = &self.project {
            let own = self.own_after(base, project);
            let own = if own.is_empty() {
                Value::Null
            } else {
                own.into()
            };
            return json!({"projectSettingsOverrides": {project: own}});
        }
        let mut after = base.clone();
        self.apply(&mut after, built_in);
        let (key, field) = split(&self.path);
        let Some(field) = field else {
            return json!({key: after[key]});
        };
        if let Some((_, switch, on)) = SWITCHES.iter().find(|(list, ..)| *list == key) {
            return json!({*switch: {"name": field, *on: read(&after, &self.path)}});
        }
        if after[key].is_array() {
            return json!({key: after[key]});
        }
        let mut patch = json!({key: {field: after[key][field]}});
        if after["worktreeCleanup"] != base["worktreeCleanup"] {
            patch["worktreeCleanup"] = after["worktreeCleanup"].clone();
        }
        patch
    }
}

fn split(path: &str) -> (&str, Option<&str>) {
    match path.split_once('.') {
        Some((key, field)) => (key, Some(field)),
        None => (path, None),
    }
}

/// The rule's name, for the fields of `storageCleanup` that a project sets as `worktreeCleanup`.
fn worktree_rule(path: &str) -> Option<&str> {
    let (key, field) = split(path);
    field.filter(|field| key == "storageCleanup" && field.starts_with("worktree"))
}

fn is_project_path(path: &str) -> bool {
    worktree_rule(path).is_some() || PROJECT_KEYS.contains(&split(path).0)
}

/// What holds for a setting of the project file while neither the file nor anyone else says.
fn without_a_choice(path: &str) -> Option<Value> {
    let (_, otherwise) = PROJECT_FILE_KEYS.iter().find(|(key, _)| *key == path)?;
    Some((*otherwise).into())
}

/// The value at `path`; a list of names reads as whether it holds the name.
fn read(settings: &Value, path: &str) -> Value {
    if let Some(rule) = worktree_rule(path)
        && !settings["worktreeCleanup"].is_null()
    {
        let rules = cleanup_rules(&settings["worktreeCleanup"], settings);
        return rules.get(rule).cloned().unwrap_or_default();
    }
    let (key, field) = split(path);
    match (&settings[key], field) {
        (whole, None) => whole.clone(),
        (Value::Array(names), Some(name)) => names.iter().any(|entry| *entry == name).into(),
        (whole, Some(field)) => whole[field].clone(),
    }
}

/// The value at `path` for a project with its `own` settings, and whether they decide it.
fn read_own(own: &Value, settings: &Value, path: &str) -> (Value, bool) {
    let inherited = read(settings, path);
    let (key, field) = match worktree_rule(path) {
        Some(rule) => ("worktreeCleanup", Some(rule)),
        None => split(path),
    };
    let Some(whole) = own.get(key) else {
        return (inherited, false);
    };
    let Some(field) = field else {
        return (whole.clone(), true);
    };
    if key == "worktreeCleanup" {
        let rules = cleanup_rules(whole, settings);
        let value = rules.get(field).cloned().unwrap_or_default();
        let differs = value != inherited;
        return (value, differs);
    }
    match whole.get(field) {
        None => (inherited, false),
        // An entry without a transport only switches the server's own entry on or off.
        Some(entry) if key == "mcpServers" && entry.get("transport").is_none() => {
            let mut merged = inherited;
            if merged.is_object() {
                merged["enabled"] = entry["enabled"].clone();
            }
            (merged, true)
        }
        Some(value) => (value.clone(), BY_NAME.contains(&key) || *value != inherited),
    }
}

/// The rules a cleanup policy comes to: its own, none, or the storage settings'.
fn cleanup_rules(cleanup: &Value, settings: &Value) -> Map<String, Value> {
    let storage = &settings["storageCleanup"];
    let keep_when = storage["worktreeKeepWhen"].clone();
    match cleanup["mode"].as_str() {
        Some("custom") => cleanup["rules"].as_object().cloned().unwrap_or_default(),
        Some("off") => [
            ("worktreeKeepWhen", keep_when),
            ("worktreeAfterDays", Value::Null),
            ("worktreeSettledAfterDays", Value::Null),
            ("worktreeOnMerge", false.into()),
            ("worktreeOnDelete", false.into()),
            ("worktreeUnchanged", false.into()),
        ]
        .into_iter()
        .map(|(rule, value)| (rule.to_owned(), value))
        .collect(),
        _ => storage
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(rule, _)| rule.starts_with("worktree"))
            .map(|(rule, value)| (rule.clone(), value.clone()))
            .collect(),
    }
}

fn write(settings: &mut Value, path: &str, value: Value) {
    let (key, field) = split(path);
    let Some(field) = field else {
        settings[key] = value;
        return;
    };
    if let Value::Array(names) = &mut settings[key] {
        names.retain(|name| name != field);
        if value == true {
            names.push(field.into());
        }
    } else if value.is_null() && BY_NAME.contains(&key) {
        members(&mut settings[key]).shift_remove(field);
    } else {
        members(&mut settings[key]).insert(field.to_owned(), value);
    }
}

/// The members of `value`, which becomes an object when it is none.
fn members(value: &mut Value) -> &mut Map<String, Value> {
    if !value.is_object() {
        *value = Value::Object(Map::new());
    }
    match value {
        Value::Object(members) => members,
        _ => unreachable!("made an object above"),
    }
}
