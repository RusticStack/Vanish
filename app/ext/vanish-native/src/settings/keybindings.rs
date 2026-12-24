//! The keyboard shortcuts a server keeps in its file.

use nsh_core::prelude::*;
use vanish_client::contracts::{EditorId, LaunchEditorInput, methods};
use vanish_client::settings::keys::{self, Rule};
use vanish_client::{Client, ServerKey};

use super::area::{self, Area, At};
use crate::live::{self, LiveValue};

/// A command and its shortcut.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct KeyRule {
    /// What it runs, such as `thread.pin`.
    pub command: String,
    /// The keys, such as `mod+shift+t`.
    pub keys: String,
    /// The condition it works under; none works everywhere.
    pub when: Option<String>,
}

impl From<Rule> for KeyRule {
    fn from(rule: Rule) -> Self {
        Self {
            command: rule.command,
            keys: rule.keys,
            when: rule.when,
        }
    }
}

impl From<KeyRule> for Rule {
    fn from(rule: KeyRule) -> Self {
        Self {
            command: rule.command,
            keys: rule.keys,
            when: rule.when.filter(|when| !when.trim().is_empty()),
        }
    }
}

/// The shortcuts of a server.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct KeybindingsState {
    /// In the file's order: a later one wins.
    pub rules: Vec<KeyRule>,
    /// What is wrong in the file.
    pub problems: Vec<String>,
}

thread_local! {
    static RULES: Area<(), Option<KeybindingsState>> = area::plain(|changes| changes.config, read);
    static IN_USE: LiveValue<Option<Vec<KeyRule>>> = LiveValue::new(
        |changes| changes.server_list || changes.servers.values().any(|server| server.config),
        in_use,
    );
}

/// The app listens to one server's shortcuts: this computer's, or else the first one's.
fn in_use(client: &Client) -> Option<Vec<KeyRule>> {
    let servers = client.servers();
    let mut told: Vec<_> = servers
        .iter()
        .filter_map(|server| Some((server.this_machine, server.config.as_ref()?)))
        .collect();
    told.sort_by_key(|(this_machine, _)| !this_machine);
    let (_, config) = told.first()?;
    Some(keys::rules(config).into_iter().map(KeyRule::from).collect())
}

fn read(client: &Client, at: &At, _: &()) -> Option<KeybindingsState> {
    let server = client.server(&at.server)?;
    let config = server.config.as_ref()?;
    Some(KeybindingsState {
        rules: keys::rules(config).into_iter().map(KeyRule::from).collect(),
        problems: keys::problems(config),
    })
}

/// The keyboard shortcuts kept by a server.
#[module]
pub struct Keybindings;

#[module]
impl Keybindings {
    /// The shortcuts the app itself listens to, or null while no server has said its own.
    pub fn in_use() -> Option<Vec<KeyRule>> {
        IN_USE.with(LiveValue::now)
    }

    /// Hears when those change.
    pub fn on_in_use(#[args(rules)] listener: Callback<Option<Vec<KeyRule>>>) -> Stop {
        IN_USE.with(|rules| rules.on_change(listener))
    }

    /// The shortcuts, or null while the server has not said them.
    pub fn now(server: String) -> Option<KeybindingsState> {
        area::now(&RULES, &At::server(server))
    }

    /// Hears every later state.
    pub fn on_change(
        server: String,
        #[args(state)] listener: Callback<Option<KeybindingsState>>,
    ) -> Stop {
        area::on_change(&RULES, At::server(server), listener)
    }

    /// Saves a shortcut, in place of another one if there is one.
    pub async fn save(
        server: String,
        rule: KeyRule,
        replaces: Option<KeyRule>,
    ) -> Result<(), String> {
        let server = ServerKey::new(server);
        let config = area::config(&server).ok();
        let old = replaces.map(Rule::from);
        let input = keys::save(config.as_deref(), &rule.into(), old.as_ref())?;
        live::command(|client| client.call::<methods::ServerUpsertKeybinding>(server, &input))
            .await?;
        Ok(())
    }

    /// Takes a shortcut out of the file.
    pub async fn remove(server: String, rule: KeyRule) -> Result<(), String> {
        let server = ServerKey::new(server);
        let config = area::config(&server).ok();
        let input = keys::remove(config.as_deref(), &rule.into())?;
        live::command(|client| client.call::<methods::ServerRemoveKeybinding>(server, &input))
            .await?;
        Ok(())
    }

    /// Opens the file in an editor of the server's computer.
    pub async fn open(server: String) -> Result<(), String> {
        let server = ServerKey::new(server);
        let config = area::config(&server)?;
        let mut editors = config.available_editors.iter().copied();
        let editor = editors.find(|editor| *editor != EditorId::FileManager);
        let input = LaunchEditorInput {
            cwd: config.keybindings_config_path.clone(),
            editor: editor.unwrap_or(EditorId::FileManager),
            position: None,
            project_root: None,
            // The file manager shows the file in its folder.
            reveal: editor.is_none().then_some(true),
        };
        live::command(|client| client.call::<methods::ShellOpenInEditor>(server, &input)).await
    }
}
