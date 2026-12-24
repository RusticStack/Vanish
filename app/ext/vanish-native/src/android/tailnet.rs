//! Whether Tailscale is on. It is the only way to the PC, so nothing is tried without it.

use std::net::IpAddr;

/// An address Tailscale gives out: 100.64.0.0/10 or fd7a:115c:a1e0::/48.
fn is_tailnet(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => v4.octets()[0] == 100 && (64..128).contains(&v4.octets()[1]),
        IpAddr::V6(v6) => v6.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0],
    }
}

/// Whether an interface of this phone holds a Tailscale address. The IPv6 range is
/// Tailscale's own; carriers use the IPv4 one too, so it counts on a tunnel only.
#[allow(unsafe_code, reason = "getifaddrs has no safe form in libc")]
pub fn is_up() -> bool {
    let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: `list` is filled by the call and freed below; entries are only read in between.
    unsafe {
        if libc::getifaddrs(&mut list) != 0 {
            return true;
        }
        let mut up = false;
        let mut next = list;
        while let Some(entry) = next.as_ref() {
            next = entry.ifa_next;
            let Some(address) = entry.ifa_addr.as_ref() else {
                continue;
            };
            if entry.ifa_flags & libc::IFF_UP as u32 == 0 {
                continue;
            }
            let ip = match i32::from(address.sa_family) {
                libc::AF_INET => {
                    let v4 = *entry.ifa_addr.cast::<libc::sockaddr_in>();
                    IpAddr::from(v4.sin_addr.s_addr.to_ne_bytes())
                }
                libc::AF_INET6 => {
                    let v6 = *entry.ifa_addr.cast::<libc::sockaddr_in6>();
                    IpAddr::from(v6.sin6_addr.s6_addr)
                }
                _ => continue,
            };
            let tunnel = std::ffi::CStr::from_ptr(entry.ifa_name)
                .to_bytes()
                .starts_with(b"tun");
            up |= is_tailnet(ip) && (ip.is_ipv6() || tunnel);
        }
        libc::freeifaddrs(list);
        up
    }
}
