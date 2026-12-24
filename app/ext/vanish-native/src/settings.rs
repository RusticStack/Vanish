//! The servers' settings, one row of the settings pages at a time. The rules are in
//! `vanish_client::settings`; here they meet the connection and TSX.

use std::cell::RefCell;

use nsh_core::prelude::*;
use vanish_client::contracts::{ServerSettings as Values, ServerUpdateSettingsInput, methods};
use vanish_client::settings::{SaveState, Scope, SettingState, Settings, Source};
use vanish_client::{Changes, Client, CommandError, Phase, ServerKey};

use crate::live::{self, Listening};

/// Whose settings are shown: a project's, a server's, or with neither all servers'.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct SettingsScope {
    /// The server, when only one is meant.
    pub server: Option<String>,
    /// The project on that server.
    pub project: Option<String>,
}

impl From<SettingsScope> for Scope {
    fn from(scope: SettingsScope) -> Self {
        match (scope.server, scope.project) {
            (Some(server), Some(project)) => Self::Project {
                server: ServerKey::new(server),
                project,
            },
            (Some(server), None) => Self::Server(ServerKey::new(server)),
            (None, _) => Self::AllServers,
        }
    }
}

/// Where a value comes from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PropEnum)]
pub enum ValueSource {
    /// Nobody changed it.
    #[default]
    BuiltIn,
    /// Set for the whole server.
    Server,
    /// Written in the repository's project file.
    ProjectFile,
    /// Set for this project.
    Project,
}

impl From<Source> for ValueSource {
    fn from(source: Source) -> Self {
        match source {
            Source::BuiltIn => Self::BuiltIn,
            Source::Server => Self::Server,
            Source::ProjectFile => Self::ProjectFile,
            Source::Project => Self::Project,
        }
    }
}

/// How far a change is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PropEnum)]
pub enum SaveStage {
    /// The server has what is shown.
    #[default]
    Saved,
    /// It is on its way.
    Saving,
    /// The server is away; it is sent when the server is back.
    Waiting,
    /// The server refused it; what is shown is not saved.
    Failed,
}

/// A project that sets something for itself.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ProjectAt {
    /// Its server.
    pub server: String,
    /// Its id there.
    pub project: String,
}

/// One setting as its row shows it.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct Setting {
    /// The value, unsaved changes included.
    pub value: JsonValue,
    /// Where it comes from.
    pub source: ValueSource,
    /// The servers in view do not agree; `value` is the first one's.
    pub mixed: bool,
    /// Shown for a project, but it belongs to the whole server.
    pub server_only: bool,
    /// Whether the server has it.
    pub save: SaveStage,
    /// Why the server refused it.
    pub error: Option<String>,
    /// The projects that set it for themselves.
    pub projects: Vec<ProjectAt>,
}

impl From<SettingState> for Setting {
    fn from(state: SettingState) -> Self {
        let (save, error) = match state.save {
            SaveState::Saved => (SaveStage::Saved, None),
            SaveState::Saving => (SaveStage::Saving, None),
            SaveState::Waiting => (SaveStage::Waiting, None),
            SaveState::Failed(error) => (SaveStage::Failed, Some(error)),
        };
        Self {
            value: state.value,
            source: state.source.into(),
            mixed: state.mixed,
            server_only: state.server_only,
            save,
            error,
            projects: state
                .overridden_in
                .into_iter()
                .map(|(server, project)| ProjectAt {
                    server: server.to_string(),
                    project,
                })
                .collect(),
        }
    }
}

/// One of the places that say something about a setting.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct Layer {
    /// The place.
    pub source: ValueSource,
    /// What it says.
    pub value: JsonValue,
}

/// An invented server for tests and pictures.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct SampleServer {
    /// Its key.
    pub server: String,
    /// What differs from the built-in settings, as the server would send it.
    pub settings: JsonValue,
    /// It is not connected.
    pub away: bool,
    /// It refuses every change with this text.
    pub refuses: Option<String>,
}

struct Watcher {
    id: u64,
    scope: Scope,
    path: String,
    held: Option<Setting>,
    listener: Callback<Option<Setting>>,
}

#[derive(Default)]
struct State {
    settings: Settings,
    watchers: Vec<Watcher>,
    last_id: u64,
    hears: Option<Listening>,
    samples: Vec<SampleServer>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn with<T>(work: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|state| work(&mut state.borrow_mut()))
}

/// Follows the client from the first question on.
fn follow() {
    if with(|state| state.hears.is_some()) {
        return;
    }
    let Some(client) = live::client() else {
        return;
    };
    let hears = live::listen(take);
    with(|state| state.hears = Some(hears));
    for server in client.servers() {
        read(&client, &server.key);
    }
    send();
}

fn take(client: &Client, changes: &Changes) {
    let mut any = false;
    for (key, what) in &changes.servers {
        if what.config || what.connection {
            read(client, key);
            any = true;
        }
    }
    if any || changes.server_list {
        send();
        post();
    }
}

fn read(client: &Client, key: &ServerKey) {
    with(|state| match client.server(key) {
        None => state.settings.remove_server(key),
        Some(server) => state.settings.set_server(
            key.clone(),
            server.connection.phase == Phase::Connected,
            server.config.as_ref().map(|config| &config.settings),
        ),
    });
}

/// Sends the next change to every server that can take one.
fn send() {
    let Some(client) = live::client() else {
        return with(answer_samples);
    };
    for server in client.servers() {
        let key = server.key.clone();
        let Some(save) = with(|state| state.settings.next_save(&key)) else {
            continue;
        };
        let input = ServerUpdateSettingsInput { patch: save.patch };
        let answer = client.call::<methods::ServerUpdateSettings>(key.clone(), &input);
        live::keep_running(async move {
            let outcome = answer.await.map(|_| ());
            with(|state| state.settings.saved(&key, save.id, outcome));
            send();
            post();
        });
    }
}

fn answer_samples(state: &mut State) {
    for sample in &state.samples {
        let key = ServerKey::new(&sample.server);
        while let Some(save) = state.settings.next_save(&key) {
            let outcome = match &sample.refuses {
                None => Ok(()),
                Some(message) => Err(CommandError::Refused {
                    tag: None,
                    message: message.clone(),
                }),
            };
            state.settings.saved(&key, save.id, outcome);
        }
    }
}

/// Tells each row what differs from what it heard last.
fn post() {
    with(|state| {
        for watcher in &mut state.watchers {
            let now = state.settings.state(&watcher.scope, &watcher.path);
            let now = now.map(Setting::from);
            if now != watcher.held {
                watcher.listener.post(now.clone());
                watcher.held = now;
            }
        }
    });
}

fn change(work: impl FnOnce(&mut Settings)) {
    follow();
    with(|state| work(&mut state.settings));
    send();
    post();
}

/// The settings kept by the servers.
#[module]
pub struct ServerSettings;

#[module]
impl ServerSettings {
    /// The setting at `path`, or null while no server has said its settings.
    pub fn now(scope: SettingsScope, path: String) -> Option<Setting> {
        with(|state| state.settings.state(&scope.into(), &path)).map(Setting::from)
    }

    /// Hears the setting now and whenever it changes.
    pub fn on_change(
        scope: SettingsScope,
        path: String,
        #[args(setting)] listener: Callback<Option<Setting>>,
    ) -> Stop {
        let id = with(|state| {
            state.last_id += 1;
            let scope = scope.into();
            let held = state.settings.state(&scope, &path).map(Setting::from);
            listener.post(held.clone());
            state.watchers.push(Watcher {
                id: state.last_id,
                scope,
                path,
                held,
                listener,
            });
            state.last_id
        });
        Stop::new(move || with(|state| state.watchers.retain(|watcher| watcher.id != id)))
    }

    /// Every place that says something about the setting, the one that decides last.
    pub fn layers(scope: SettingsScope, path: String) -> Vec<Layer> {
        let layers = with(|state| state.settings.layers(&scope.into(), &path));
        layers
            .into_iter()
            .map(|(source, value)| Layer {
                source: source.into(),
                value,
            })
            .collect()
    }

    /// Starts following the servers. Call it once, before the first row.
    pub fn follow(_cx: &mut ModuleCx) {
        follow();
        post();
    }

    /// Changes a setting: shown at once, saved as soon as the server can take it.
    pub fn set(scope: SettingsScope, path: String, value: JsonValue, _cx: &mut ModuleCx) {
        change(|settings| settings.set(&scope.into(), &path, value));
    }

    /// Puts a setting back to what holds without it.
    pub fn reset(scope: SettingsScope, path: String, _cx: &mut ModuleCx) {
        change(|settings| settings.reset(&scope.into(), &path));
    }

    /// Sends a refused change again.
    pub fn retry(scope: SettingsScope, path: String, _cx: &mut ModuleCx) {
        change(|settings| settings.retry(&scope.into(), &path));
    }

    /// Drops an unsaved change.
    pub fn discard(scope: SettingsScope, path: String, _cx: &mut ModuleCx) {
        change(|settings| settings.discard(&scope.into(), &path));
    }

    /// Puts invented servers in place of real ones. Does nothing while the app is connected.
    pub fn sample(servers: Vec<SampleServer>, _cx: &mut ModuleCx) {
        if live::client().is_some() {
            return;
        }
        with(|state| {
            let old: Vec<_> = state.samples.drain(..).collect();
            for gone in old {
                if servers.iter().all(|server| server.server != gone.server) {
                    state.settings.remove_server(&ServerKey::new(gone.server));
                }
            }
            for server in &servers {
                let mut values = serde_json::to_value(Values::default()).unwrap_or_default();
                merge(&mut values, server.settings.clone());
                match serde_json::from_value::<Values>(values) {
                    Ok(values) => {
                        let key = ServerKey::new(&server.server);
                        state.settings.set_server(key, !server.away, Some(&values));
                    }
                    Err(error) => eprintln!("vanish: the sample settings are wrong: {error}"),
                }
            }
            state.samples = servers;
        });
        send();
        post();
    }
}

fn merge(into: &mut JsonValue, from: JsonValue) {
    match (into, from) {
        (JsonValue::Object(into), JsonValue::Object(from)) => {
            for (key, value) in from {
                merge(into.entry(key).or_insert(JsonValue::Null), value);
            }
        }
        (into, from) => *into = from,
    }
}
