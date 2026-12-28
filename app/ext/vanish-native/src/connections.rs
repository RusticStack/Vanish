//! The servers the app is connected to.

use nsh_core::prelude::*;
use vanish_client::contracts::{ServerUpdate, methods};
use vanish_client::{Client, CommandError, Phase, ServerConfig, ServerKey, VERSION};

use crate::live::{self, LiveValue};
use crate::server::is_older;

/// One server and how its connection stands.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct Connection {
    /// The app's own name for it, stable across restarts.
    pub server: String,
    /// The name people see.
    pub label: String,
    /// Whether commands reach it now.
    pub connected: bool,
    /// The line that says how it stands.
    pub text: String,
    /// The version of Vanish there, when it is not the app's.
    pub other_version: Option<String>,
    /// That one is older and can replace itself with the app's.
    pub can_update: bool,
}

thread_local! {
    static ALL: LiveValue<Vec<Connection>> = LiveValue::new(
        |changes| changes.server_list || changes.servers.values().any(|server| server.connection || server.config),
        read,
    );
}

fn read(client: &Client) -> Vec<Connection> {
    client
        .servers()
        .iter()
        .map(|server| Connection {
            server: server.key.to_string(),
            label: server.label.clone(),
            connected: server.connection.phase == Phase::Connected,
            text: server.connection.text(),
            other_version: server
                .config
                .as_ref()
                .map(|config| config.environment.server_version.clone())
                .filter(|version| version != VERSION),
            can_update: server.config.as_deref().is_some_and(can_update),
        })
        .collect()
}

pub(crate) fn can_update(config: &ServerConfig) -> bool {
    let there = &config.environment;
    there.capabilities.updates_itself && is_older(&there.server_version, VERSION)
}

/// Gives a server the app's version. Returns once it has it, or why it stays as it is.
pub(crate) async fn update(client: &Client, server: ServerKey) -> Result<(), String> {
    let version = VERSION.to_owned();
    let done = client.call::<methods::ServerUpdateItself>(server, &ServerUpdate { version });
    match done.await {
        // The new version is on its way up.
        Ok(_) | Err(CommandError::ConnectionLost) => Ok(()),
        Err(error) => Err(error.to_string()),
    }
}

/// The servers the app is connected to.
#[module]
pub struct Connections;

#[module]
impl Connections {
    /// Every server.
    pub fn now() -> Vec<Connection> {
        ALL.with(LiveValue::now)
    }

    /// Hears every later state.
    pub fn on_change(#[args(connections)] listener: Callback<Vec<Connection>>) -> Stop {
        ALL.with(|all| all.on_change(listener))
    }

    /// Tries again at once instead of waiting for the next attempt.
    pub fn retry(server: String) {
        if let Some(client) = live::client() {
            client.retry(ServerKey::new(server));
        }
    }

    /// Gives a server with `can_update` the app's version.
    pub async fn update(server: String) -> Result<(), String> {
        let client = live::client().ok_or("Not connected to a server.")?;
        update(&client, ServerKey::new(server)).await
    }
}
