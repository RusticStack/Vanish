//! What the sessions ask of the computer: servers agents left running, and the network.

use std::collections::HashSet;
use std::net::IpAddr;

use vanish_contracts::ThreadId;
use vanish_core::model::BoxFuture;
use vanish_core::sessions::Machine;
use vanish_machine::LocalServers;

pub(crate) struct Computer(pub(crate) LocalServers);

impl Machine for Computer {
    fn has_agent_server<'a>(&'a self, thread_id: &'a ThreadId) -> BoxFuture<'a, bool> {
        Box::pin(async move {
            let threads = HashSet::from([thread_id.clone()]);
            self.0.has_agent_server(&threads).await
        })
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
}
