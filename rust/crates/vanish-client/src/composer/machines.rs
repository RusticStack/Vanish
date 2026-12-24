//! The machines a new chat can start on.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use vanish_contracts::{HostResourcesSnapshot, methods};

use super::models::{is_enabled, provider, provider_problem};
use super::wire::{Reply, call, run};
use crate::{Client, Id, Phase, ServerKey, ServerSnapshot};

/// A machine that does not say in this time how busy it is, is not chosen.
const ANSWERS_WITHIN: Duration = Duration::from_secs(5);
/// The share of a machine the user set none for.
const USUAL_SHARE: u8 = 50;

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

/// Whether the account can work there.
fn takes(server: &ServerSnapshot, project: &str, instance: &str) -> bool {
    server.config.as_deref().is_some_and(|config| {
        provider(config, instance).is_some_and(|provider| {
            is_enabled(config, Some(project), provider) && provider_problem(provider).is_none()
        })
    })
}

/// How much a machine can take, weighed with the share the user gave it. `None`: nothing.
fn room(resources: &HostResourcesSnapshot, share: u8) -> Option<f64> {
    #[expect(
        clippy::cast_precision_loss,
        reason = "sizes of memory, for a comparison"
    )]
    let memory = resources.available_memory_bytes as f64 / resources.total_memory_bytes as f64;
    #[expect(clippy::cast_precision_loss, reason = "a number of processors")]
    let processors = resources.cpu_count as f64;
    let busy = resources.cpu_utilization?;
    // The memory of a machine that has none is not a number.
    (share > 0 && busy < 0.95 && memory > 0.05)
        .then(|| f64::from(share) * processors * (1.0 - busy) * memory)
        .filter(|room| *room > 0.0)
}

/// The machine with the most room of those that have the project and the account. One that is
/// often off can leave in the middle of the work, so it is taken only when no other can.
pub fn least_busy(
    client: &Client,
    places: &[Machine],
    shares: &HashMap<String, u8>,
    instance: &str,
) -> Reply<Option<ServerKey>> {
    let able = places.iter().filter_map(|place| {
        let server = client.server(&place.server).filter(|_| place.connected)?;
        let share = *shares.get(place.server.as_str()).unwrap_or(&USUAL_SHARE);
        let stays = server.config.as_ref()?.environment.always_on != Some(false);
        takes(&server, place.project.as_ref()?, instance)
            .then(|| (place.server.clone(), share, stays))
    });
    let able: Vec<_> = able.filter(|(_, share, _)| *share > 0).collect();
    run(client, move |core| async move {
        let asked: Vec<_> = able
            .into_iter()
            .map(|(server, share, stays)| {
                let core = core.clone();
                tokio::task::spawn_local(async move {
                    let empty = json!({});
                    let resources =
                        call::<methods::ServerGetHostResources>(&core, &server, &empty, true);
                    let resources = tokio::time::timeout(ANSWERS_WITHIN, resources)
                        .await
                        .ok()?
                        .ok()?;
                    Some((stays, room(&resources, share)?, server))
                })
            })
            .collect();
        let mut best: Option<(bool, f64, ServerKey)> = None;
        for answer in asked {
            if let Ok(Some(next)) = answer.await
                && best
                    .as_ref()
                    .is_none_or(|best| (next.0, next.1) > (best.0, best.1))
            {
                best = Some(next);
            }
        }
        Ok(best.map(|(_, _, server)| server))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_busy_or_full_machine_has_no_room_and_a_share_weighs() {
        let machine = |busy: f64, free: u64| HostResourcesSnapshot {
            sampled_at: 0,
            cpu_utilization: Some(busy),
            cpu_count: 8,
            available_memory_bytes: free,
            total_memory_bytes: 100,
            disk_free_bytes: None,
            disk_total_bytes: None,
            disks: None,
        };
        assert_eq!(room(&machine(0.96, 50), 50), None);
        assert_eq!(room(&machine(0.1, 4), 50), None);
        assert_eq!(room(&machine(0.1, 50), 0), None);
        assert!(room(&machine(0.5, 50), 100) > room(&machine(0.1, 50), 50));
        assert!(room(&machine(0.5, 50), 50) < room(&machine(0.1, 50), 50));
    }
}
