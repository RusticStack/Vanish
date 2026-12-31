//! A phone may see just one route for the entire tailnet. When the computer comes online
//! it can tell the owner's phones which port to ask. No name or address travels in a packet.

use std::net::{IpAddr, SocketAddr, UdpSocket};

/// Where a phone listens while the user is adding a computer.
pub const PORT: u16 = 8264;
const HEADER: &[u8] = b"vanish/1";

/// Excludes the local Tailscale service addresses, which belong to no peer.
#[must_use]
pub const fn peer(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.octets()[0] == 100
                && v4.octets()[1] & 0xc0 == 64
                && !matches!(v4.octets(), [100, 100, 100, 100])
        }
        IpAddr::V6(v6) => {
            matches!(v6.segments(), [0xfd7a, 0x115c, 0xa1e0, ..])
                && !matches!(v6.segments(), [_, _, _, 0, 0, 0, 0, 0x53])
        }
    }
}

fn packet(port: u16) -> Vec<u8> {
    [HEADER, &port.to_be_bytes()].concat()
}

/// A hint only. The phone must still ask the sender for its Vanish environment.
#[must_use]
pub fn sender(ip: IpAddr, bytes: &[u8]) -> Option<SocketAddr> {
    let port = u16::from_be_bytes(bytes.strip_prefix(HEADER)?.try_into().ok()?);
    (port != 0 && peer(ip)).then(|| SocketAddr::new(ip, port))
}

/// Best effort, only from a local Tailscale address and only to the owner's phones.
pub fn announce(addresses: impl IntoIterator<Item = IpAddr>, phones: &[IpAddr], port: u16) {
    if phones.is_empty() || port == 0 {
        return;
    }
    let bytes = packet(port);
    for local in addresses.into_iter().filter(|ip| peer(*ip)) {
        let Ok(socket) = UdpSocket::bind((local, 0)) else {
            continue;
        };
        if socket.set_nonblocking(true).is_err() {
            continue;
        }
        for &phone in phones.iter().take(32) {
            if peer(phone) && phone != local && phone.is_ipv4() == local.is_ipv4() {
                let _ = socket.send_to(&bytes, (phone, PORT));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn only_a_vanish_port_at_the_actual_sending_address() {
        let pc = "100.72.4.2".parse().unwrap();
        assert_eq!(sender(pc, &packet(8547)), Some(SocketAddr::new(pc, 8547)));
        assert!(sender(pc, &packet(0)).is_none());
        assert!(sender(pc, b"vanish/1").is_none());
        assert!(sender(pc, b"vanish/1other-host:8264").is_none());
        for ip in [
            "127.0.0.1",
            "192.168.0.1",
            "100.100.100.100",
            "fd7a:115c:a1e0::53",
            "2001:db8::1",
        ] {
            assert!(sender(ip.parse().unwrap(), &packet(PORT)).is_none());
        }
    }
}
