//! Which way connections to the internet leave this computer.

#[cfg(target_os = "linux")]
use std::net::{IpAddr, UdpSocket};

/// The address new connections to the internet leave from; `None` offline. Nothing is sent: only
/// the routes are asked.
#[cfg(target_os = "linux")]
#[must_use]
pub fn internet_address() -> Option<IpAddr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    // Reserved for documentation: nobody has it.
    socket.connect("192.0.2.1:443").ok()?;
    Some(socket.local_addr().ok()?.ip())
}

/// Whether each address belongs to a network card, not to a tunnel, which has no hardware address.
/// True when the cards cannot be listed.
#[cfg(target_os = "linux")]
#[must_use]
pub fn are_on_network_cards(addresses: &[IpAddr]) -> bool {
    let Ok(interfaces) = netwatcher::list_interfaces() else {
        return true;
    };
    let cards: Vec<_> = interfaces
        .into_values()
        .filter(|interface| interface.hw_addr.bytes().any(|c| c != b'0' && c != b':'))
        .collect();
    addresses.iter().all(|address| {
        (cards.iter()).any(|card| card.ips.iter().any(|record| record.ip == *address))
    })
}
