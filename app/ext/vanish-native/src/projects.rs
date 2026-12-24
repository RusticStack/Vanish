//! The projects of every server. There are few, so TSX is given all of them.

use nsh_core::prelude::*;
use vanish_client::Client;

use crate::live::LiveValue;

/// A folder that agents work in.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct Project {
    /// The server it is on.
    pub server: String,
    /// Its id on that server.
    pub id: String,
    /// The name people see.
    pub title: String,
    /// The folder on that server.
    pub path: String,
}

thread_local! {
    static ALL: LiveValue<Vec<Project>> = LiveValue::new(
        |changes| changes.server_list || changes.servers.values().any(|server| server.projects),
        read,
    );
}

fn read(client: &Client) -> Vec<Project> {
    let mut all = Vec::new();
    for server in client.servers() {
        for project in server.chats.projects.values() {
            all.push(Project {
                server: server.key.to_string(),
                id: project.id.as_str().to_owned(),
                title: project.title.clone(),
                path: project.workspace_root.clone(),
            });
        }
    }
    all
}

/// The projects of every server.
#[module]
pub struct Projects;

#[module]
impl Projects {
    /// Every project, in the server's order.
    pub fn now() -> Vec<Project> {
        ALL.with(LiveValue::now)
    }

    /// Hears every later state.
    pub fn on_change(#[args(projects)] listener: Callback<Vec<Project>>) -> Stop {
        ALL.with(|all| all.on_change(listener))
    }
}
