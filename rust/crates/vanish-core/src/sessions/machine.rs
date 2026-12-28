//! What the sessions ask of the computer they run on.

use std::net::IpAddr;

use vanish_contracts::ThreadId;

use crate::model::BoxFuture;

/// The server answers these for real. Without it no session is kept open for a server its agent
/// started, and none is closed because the network changed.
pub trait Machine: Send + Sync {
    /// Whether the agent of this thread left a program behind that listens on a port, such as a
    /// dev server. `processes` are those of [`crate::model::ProviderSession::processes`].
    /// A failed scan returns `None` so it cannot close a session.
    fn has_agent_server<'a>(
        &'a self,
        thread_id: &'a ThreadId,
        processes: Vec<u32>,
    ) -> BoxFuture<'a, Option<bool>>;

    /// The address new connections to the internet leave from; `None` offline, and where asking
    /// is not possible.
    fn internet_address(&self) -> Option<IpAddr>;

    /// Whether each address belongs to a network card there is now. True when that cannot be told.
    fn are_on_network_cards(&self, addresses: &[IpAddr]) -> bool;

    /// Whether the thread's last agent died because memory ran out. May wait a moment for the
    /// system to say so.
    fn out_of_memory<'a>(&'a self, _thread_id: &'a ThreadId) -> BoxFuture<'a, bool> {
        Box::pin(async { false })
    }

    /// Another session opens for the thread: its last agent no longer answers for it.
    fn forget_agent(&self, _thread_id: &ThreadId) {}
}

/// Whether the connections opened from `last` are dead now that `now` is used: their network is
/// gone, or a tunnel, which is no card, took over or ended. Between two cards they usually live on.
pub(super) fn connections_died(machine: &dyn Machine, last: IpAddr, now: IpAddr) -> bool {
    last != now && !machine.are_on_network_cards(&[last, now])
}
