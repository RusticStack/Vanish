//! The servers the app is connected to.

use nsh_core::prelude::*;
use vanish_client::{Client, Phase, ServerKey};

use crate::live::{self, LiveValue};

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
}

thread_local! {
    static ALL: LiveValue<Vec<Connection>> = LiveValue::new(
        |changes| changes.server_list || changes.servers.values().any(|server| server.connection),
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
        })
        .collect()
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
}
