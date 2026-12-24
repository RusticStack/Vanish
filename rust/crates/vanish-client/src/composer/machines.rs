//! The machines a new chat can start on.

use std::sync::Arc;

use crate::{Id, Phase, ServerKey, ServerSnapshot};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Machine {
    pub server: ServerKey,
    pub label: String,
    pub connected: bool,
    /// The same repository on that machine.
    pub project: Option<Id>,
}

fn repository<'a>(server: &'a ServerSnapshot, project: &str) -> Option<&'a str> {
    let identity = server
        .chats
        .projects
        .get(project)?
        .repository_identity
        .as_ref()?;
    Some(identity.as_ref()?.canonical_key.as_str())
}

/// Every machine, with where it has the project of the new chat.
#[must_use]
pub fn machines(
    servers: &[Arc<ServerSnapshot>],
    here: &ServerKey,
    project: Option<&Id>,
) -> Vec<Machine> {
    let wanted = project.and_then(|project| {
        let server = servers.iter().find(|server| server.key == *here)?;
        repository(server, project)
    });
    servers
        .iter()
        .map(|server| {
            let project = if server.key == *here {
                project.cloned()
            } else {
                wanted.and_then(|wanted| {
                    let mut ids = server.chats.projects.keys();
                    ids.find(|id| repository(server, id) == Some(wanted))
                        .cloned()
                })
            };
            Machine {
                server: server.key.clone(),
                label: server.label.clone(),
                connected: server.connection.phase == Phase::Connected,
                project,
            }
        })
        .collect()
}
