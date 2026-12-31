//! What the sessions ask of the computer: servers agents left running, the network, and why an
//! agent died.

use std::net::IpAddr;
#[cfg(target_os = "linux")]
use std::sync::Arc;

use vanish_contracts::ThreadId;
use vanish_core::model::BoxFuture;
use vanish_core::sessions::Machine;
use vanish_machine::{CommandStops, LocalServers};
use vanish_providers::registry::Providers;

pub(crate) struct Computer {
    pub(crate) servers: LocalServers,
    #[cfg(target_os = "linux")]
    pub(crate) scopes: Arc<vanish_terminal::process::AgentScopes>,
}

/// The user stops a local server that an agent runs as a command: the agent's chat is told.
pub(crate) struct Stops(pub(crate) Providers);

impl CommandStops for Stops {
    #[cfg(unix)]
    fn identify<'a>(
        &'a self,
        launcher: u32,
        script: &'a str,
    ) -> BoxFuture<'a, Option<(ThreadId, String)>> {
        Box::pin(self.0.command_at(launcher, script))
    }

    fn stopped<'a>(&'a self, command: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(self.0.command_stopped(command))
    }

    fn abandoned<'a>(&'a self, command: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(self.0.command_stop_abandoned(command))
    }
}

impl Machine for Computer {
    fn has_agent_server<'a>(
        &'a self,
        thread_id: &'a ThreadId,
        processes: Vec<u32>,
    ) -> BoxFuture<'a, Option<bool>> {
        Box::pin(self.servers.has_agent_server(thread_id, processes))
    }

    #[cfg(target_os = "linux")]
    fn internet_address(&self) -> Option<IpAddr> {
        vanish_machine::internet_address()
    }

    /// The question may make the Windows firewall ask the user.
    #[cfg(not(target_os = "linux"))]
    fn internet_address(&self) -> Option<IpAddr> {
        None
    }

    #[cfg(target_os = "linux")]
    fn are_on_network_cards(&self, addresses: &[IpAddr]) -> bool {
        vanish_machine::are_on_network_cards(addresses)
    }

    #[cfg(not(target_os = "linux"))]
    fn are_on_network_cards(&self, _addresses: &[IpAddr]) -> bool {
        true
    }

    #[cfg(target_os = "linux")]
    fn out_of_memory<'a>(&'a self, thread_id: &'a ThreadId) -> BoxFuture<'a, bool> {
        Box::pin(self.scopes.oom_killed(thread_id.as_str()))
    }

    #[cfg(target_os = "linux")]
    fn forget_agent(&self, thread_id: &ThreadId) {
        self.scopes.clear(thread_id.as_str());
    }
}
